using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailDetailTests
{
    private static readonly DateTimeOffset At = new(2026, 12, 14, 12, 0, 0, TimeSpan.Zero);

    [Fact]
    public void Cpu_tiles_follow_the_processor_number_and_name_only_a_known_class()
    {
        var cores = new List<CpuCoreSample>
        {
            new(Index: 3, Percent: 12, Class: CpuClass.Performance),
            new(Index: 0, Percent: 40, Class: CpuClass.Efficiency),
            new(Index: 1, Percent: 0, Class: CpuClass.Unknown),
        };

        var detail = RailDetailText.Build(RailItem.Cpu, Sample(cpu: CpuAt(37, cores)));

        Assert.Equal("37%", detail.Headline);
        Assert.Null(detail.Status);
        Assert.Equal(RailDetailText.LogicalProcessors, detail.TilesHeading);
        Assert.Null(detail.TilesNote);
        Assert.Equal(3, detail.Tiles.Count);

        // The list arrived out of order and in the sampler's order of interest; the panel
        // reads it by the processor's own number and numbers it from one for a person.
        Assert.Equal("1", detail.Tiles[0].Label);
        Assert.Equal("E", detail.Tiles[0].Class);
        Assert.Equal<double?>(40, detail.Tiles[0].Percent);

        Assert.Equal("2", detail.Tiles[1].Label);
        Assert.Null(detail.Tiles[1].Class);
        Assert.Equal<double?>(0, detail.Tiles[1].Percent);

        Assert.Equal("4", detail.Tiles[2].Label);
        Assert.Equal("P", detail.Tiles[2].Class);
    }

    [Fact]
    public void Cpu_without_per_processor_counters_keeps_the_headline_and_says_so()
    {
        var detail = RailDetailText.Build(RailItem.Cpu, Sample(cpu: CpuAt(21, [])));

        Assert.Equal("21%", detail.Headline);
        Assert.Empty(detail.Tiles);
        Assert.Equal(RailDetailText.NoPerProcessor, detail.TilesNote);
    }

    [Fact]
    public void Cpu_keeps_128_processors_in_index_order()
    {
        var cores = new List<CpuCoreSample>(128);

        for (var index = 0; index < 128; index++)
        {
            cores.Add(new CpuCoreSample(index, index % 101, CpuClass.Unknown));
        }

        var detail = RailDetailText.Build(RailItem.Cpu, Sample(cpu: CpuAt(25, cores)));

        Assert.Equal(128, detail.Tiles.Count);
        Assert.Equal("1", detail.Tiles[0].Label);
        Assert.Equal("128", detail.Tiles[127].Label);

        // An unknown class is not guessed from a position in the list.
        Assert.All(detail.Tiles, tile => Assert.Null(tile.Class));
    }

    [Fact]
    public void Graphics_lists_each_adapter_with_at_most_three_engines()
    {
        var engines = new List<GpuEngineLoad>
        {
            new("3D", 42),
            new("Copy", 11),
            new("VideoDecode", 7),
            new("VideoEncode", 3),
        };

        var adapters = new List<GpuAdapterLoad> { new("Arc Graphics", "0x0", engines, 42) };
        var gpu = new GpuSample(MetricReading.Of(42), adapters, null, null, At);

        var detail = RailDetailText.Build(RailItem.Gpu, Sample(gpu: gpu));

        Assert.Equal(4, detail.Rows.Count);
        Assert.Equal("Arc Graphics", detail.Rows[0].Label);
        Assert.Equal("42%", detail.Rows[0].Value);
        Assert.Equal("Arc Graphics \u00b7 3D", detail.Rows[1].Label);
        Assert.Equal("Arc Graphics \u00b7 Copy", detail.Rows[2].Label);
        Assert.Equal("Arc Graphics \u00b7 VideoDecode", detail.Rows[3].Label);

        // The fourth engine was reported, but the panel lists the busiest three only.
        Assert.DoesNotContain(detail.Rows, row => row.Label.EndsWith("VideoEncode", StringComparison.Ordinal));
    }

    [Fact]
    public void Graphics_shows_dedicated_memory_only_when_both_figures_exist()
    {
        var half = new GpuSample(MetricReading.Of(10), [], 1UL << 30, null, At);
        var both = new GpuSample(MetricReading.Of(10), [], 1UL << 30, 4UL << 30, At);

        var missing = RailDetailText.Build(RailItem.Gpu, Sample(gpu: half));
        var present = RailDetailText.Build(RailItem.Gpu, Sample(gpu: both));

        Assert.DoesNotContain(missing.Rows, row => row.Label == "Dedicated memory");

        var memory = Assert.Single(present.Rows, row => row.Label == "Dedicated memory");
        Assert.Equal("1 GB of 4 GB", memory.Value);
    }

    [Fact]
    public void Disk_keeps_a_missing_rate_missing_and_labels_each_volume()
    {
        var volumes = new List<VolumeUsage> { new("C:\\", 1000UL << 30, 250UL << 30) };
        var disk = new DiskSample(MetricReading.Of(5), 12.4 * 1024 * 1024, null, volumes, At);

        var detail = RailDetailText.Build(RailItem.Disk, Sample(disk: disk));

        Assert.Equal("12.4 MB/s", detail.Rows[0].Value);
        Assert.Equal("\u2014", detail.Rows[1].Value);

        var volume = detail.Rows[2];
        Assert.Equal("C:\\", volume.Label);
        Assert.Contains(" of ", volume.Value, StringComparison.Ordinal);
        Assert.DoesNotContain(detail.Rows, row => row.Value.Length == 0);
    }

    [Fact]
    public void Memory_reports_used_over_total_only_when_the_size_is_known()
    {
        var known = RailDetailText.Build(RailItem.Memory, Sample(memory: MemoryAt(total: 16UL << 30, available: 4UL << 30)));
        var unknown = RailDetailText.Build(RailItem.Memory, Sample(memory: MemoryAt(total: 0, available: 0)));

        var row = Assert.Single(known.Rows);
        Assert.Equal("Physical memory", row.Label);
        Assert.Equal("12 GB of 16 GB", row.Value);

        Assert.Empty(unknown.Rows);
        Assert.Equal(RailDetailText.Unavailable, unknown.Status);
    }

    [Fact]
    public void A_machine_without_a_battery_has_a_missing_figure_and_no_state_row()
    {
        var detail = RailDetailText.Build(RailItem.Battery, Sample(battery: null));

        Assert.Equal(RailDetailText.Unavailable, detail.Status);
        Assert.Empty(detail.Rows);
    }

    [Fact]
    public void A_battery_that_is_present_reports_its_state_and_remaining_time()
    {
        var battery = new BatterySample(Present: true, Percent: 64, Charging: false, Remaining: TimeSpan.FromMinutes(64));

        var detail = RailDetailText.Build(RailItem.Battery, Sample(battery: battery));

        Assert.Null(detail.Status);
        Assert.Equal("64%", detail.Headline);
        Assert.Equal("State", detail.Rows[0].Label);
        Assert.Equal("Not charging", detail.Rows[0].Value);
        Assert.Equal("Remaining", detail.Rows[1].Label);
        Assert.Equal("1:04:00", detail.Rows[1].Value);
    }

    [Fact]
    public void An_unavailable_reading_says_so_instead_of_showing_a_zero()
    {
        var cpu = new CpuSample(
            MetricReading.Unavailable("the counters could not be read"),
            [],
            At);

        var detail = RailDetailText.Build(RailItem.Cpu, Sample(cpu: cpu));

        Assert.Equal(RailDetailText.Unavailable, detail.Status);
        Assert.Equal("\u2014", detail.Headline);
    }

    [Fact]
    public void The_chart_places_points_on_elapsed_time_and_draws_a_zero()
    {
        var series = new List<RailHistoryPoint>
        {
            new(At, 0, false),
            new(At.AddSeconds(10), 50, false),
            new(At.AddSeconds(20), 100, false),
        };

        var run = Assert.Single(RailChartLayout.Runs(series, At, At.AddSeconds(60)));

        Assert.Equal(3, run.Points.Count);

        // A zero is a reading at the bottom of the plot, not a gap at the top.
        Assert.Equal(0d, run.Points[0].X, 6);
        Assert.Equal(0.9, run.Points[0].Y, 6);

        Assert.Equal(10d / 60, run.Points[1].X, 6);
        Assert.Equal(0.5, run.Points[1].Y, 6);

        Assert.Equal(20d / 60, run.Points[2].X, 6);
        Assert.Equal(0.1, run.Points[2].Y, 6);
    }

    [Fact]
    public void The_chart_breaks_at_a_missing_reading_and_invents_no_point_for_it()
    {
        var series = new List<RailHistoryPoint>
        {
            new(At, 40, false),
            new(At.AddSeconds(10), null, false),
            new(At.AddSeconds(20), 40, true),
            new(At.AddSeconds(30), 50, false),
        };

        var runs = RailChartLayout.Runs(series, At, At.AddSeconds(60));

        Assert.Equal(2, runs.Count);
        Assert.Single(runs[0].Points);
        Assert.Equal(2, runs[1].Points.Count);
        Assert.Equal(20d / 60, runs[1].Points[0].X, 6);
    }

    [Fact]
    public void The_chart_draws_only_the_window_it_is_given()
    {
        var series = new List<RailHistoryPoint>
        {
            new(At.AddSeconds(-1), 30, false),
            new(At.AddSeconds(30), 30, false),
            new(At.AddSeconds(61), 30, false),
        };

        var run = Assert.Single(RailChartLayout.Runs(series, At, At.AddSeconds(60)));

        var point = Assert.Single(run.Points);
        Assert.Equal(0.5, point.X, 6);
    }

    [Fact]
    public void A_chart_needs_two_joined_readings_before_it_collects_a_line()
    {
        var single = new List<RailHistoryPoint> { new(At, 40, false) };
        var joined = new List<RailHistoryPoint>
        {
            new(At, 40, false),
            new(At.AddSeconds(1), 42, false),
        };
        var broken = new List<RailHistoryPoint>
        {
            new(At, 40, false),
            new(At.AddSeconds(1), 42, true),
        };

        Assert.False(RailDetailText.HasConnectableReadings(single));
        Assert.True(RailDetailText.HasConnectableReadings(joined));
        Assert.False(RailDetailText.HasConnectableReadings(broken));
    }

    private static CpuSample CpuAt(double total, IReadOnlyList<CpuCoreSample> cores) =>
        new(MetricReading.Of(total), cores, At);

    private static MemorySnapshot MemoryAt(ulong total, ulong available) => new()
    {
        TotalPhysicalBytes = total,
        AvailablePhysicalBytes = available,
        CommitLimitBytes = total,
        CommitChargeBytes = total > available ? total - available : 0UL,
        CapturedAt = At,
    };

    private static RailSample Sample(
        CpuSample? cpu = null,
        GpuSample? gpu = null,
        MemorySnapshot? memory = null,
        DiskSample? disk = null,
        BatterySample? battery = null) => new(
            cpu ?? CpuAt(25, []),
            gpu ?? new GpuSample(MetricReading.Of(10), [], null, null, At),
            memory ?? MemoryAt(1000, 500),
            disk ?? new DiskSample(MetricReading.Of(5), null, null, [], At),
            battery,
            null,
            At);
}
