using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailCardTextTests
{
    private static readonly DateTimeOffset At = new(2026, 12, 14, 12, 0, 0, TimeSpan.Zero);

    [Fact]
    public void The_processor_card_names_how_many_processors_were_measured()
    {
        var cores = Enumerable.Range(0, 18)
            .Select(index => new CpuCoreSample(index, 20, CpuClass.Performance))
            .ToList();

        var sample = Sample(cpu: new CpuSample(MetricReading.Of(37), cores, At));

        Assert.Equal("37%", RailCardText.Headline(RailItem.Cpu, sample));
        Assert.Equal("18 logical processors", RailCardText.Line(RailItem.Cpu, sample));
    }

    [Fact]
    public void One_processor_is_named_in_the_singular()
    {
        var cores = new[] { new CpuCoreSample(0, 12, CpuClass.Unknown) };

        var sample = Sample(cpu: new CpuSample(MetricReading.Of(12), cores, At));

        Assert.Equal("1 logical processor", RailCardText.Line(RailItem.Cpu, sample));
    }

    [Fact]
    public void An_unavailable_processor_reading_keeps_its_reason()
    {
        var sample = Sample(cpu: new CpuSample(
            MetricReading.Unavailable("the processor counters could not be opened"),
            [],
            At));

        Assert.Equal("—", RailCardText.Headline(RailItem.Cpu, sample));
        Assert.Equal(
            "the processor counters could not be opened",
            RailCardText.Line(RailItem.Cpu, sample));
    }

    [Fact]
    public void A_processor_without_per_core_detail_says_nothing_extra()
    {
        var sample = Sample(cpu: new CpuSample(MetricReading.Of(8), [], At));

        Assert.Equal("8%", RailCardText.Headline(RailItem.Cpu, sample));
        Assert.Null(RailCardText.Line(RailItem.Cpu, sample));
    }

    [Fact]
    public void Zero_is_a_reading_and_not_a_missing_figure()
    {
        var sample = Sample(cpu: new CpuSample(MetricReading.Of(0), [], At));

        Assert.Equal("0%", RailCardText.Headline(RailItem.Cpu, sample));
    }

    [Fact]
    public void The_graphics_card_names_the_busiest_adapter()
    {
        var sample = Sample(gpu: new GpuSample(
            MetricReading.Of(64),
            [
                new GpuAdapterLoad("Integrated graphics", "0x0000_0001", [], 22),
                new GpuAdapterLoad("Discrete card", "0x0000_0002", [], 64),
            ],
            null,
            null,
            At));

        Assert.Equal("64%", RailCardText.Headline(RailItem.Gpu, sample));
        Assert.Equal("Discrete card", RailCardText.Line(RailItem.Gpu, sample));
    }

    [Fact]
    public void Two_adapters_at_the_same_load_name_the_first_one_every_time()
    {
        var sample = Sample(gpu: new GpuSample(
            MetricReading.Of(50),
            [
                new GpuAdapterLoad("First adapter", "0x0000_0001", [], 50),
                new GpuAdapterLoad("Second adapter", "0x0000_0002", [], 50),
            ],
            null,
            null,
            At));

        Assert.Equal("First adapter", RailCardText.Line(RailItem.Gpu, sample));
    }

    [Fact]
    public void A_machine_with_no_graphics_counters_says_so()
    {
        var sample = Sample(gpu: new GpuSample(
            MetricReading.Unavailable("no graphics counter answered"),
            [],
            null,
            null,
            At));

        Assert.Equal("—", RailCardText.Headline(RailItem.Gpu, sample));
        Assert.Equal("no graphics counter answered", RailCardText.Line(RailItem.Gpu, sample));
    }

    [Fact]
    public void The_memory_card_shows_used_of_total()
    {
        var sample = Sample(memory: Memory(total: 16UL << 30, available: 6UL << 30));

        // 10 of 16 GiB in use.
        Assert.Equal("63%", RailCardText.Headline(RailItem.Memory, sample));
        Assert.Equal("10 GB of 16 GB in use", RailCardText.Line(RailItem.Memory, sample));
    }

    [Fact]
    public void A_machine_that_reports_no_installed_memory_shows_no_percentage()
    {
        var sample = Sample(memory: Memory(total: 0, available: 0));

        Assert.Equal("—", RailCardText.Headline(RailItem.Memory, sample));
        Assert.Null(RailCardText.Line(RailItem.Memory, sample));
    }

    [Fact]
    public void The_disk_card_shows_read_and_write_and_never_volume_fullness()
    {
        var sample = Sample(disk: new DiskSample(
            MetricReading.Of(72),
            16UL * 1024 * 1024,
            0,
            [new VolumeUsage("System (C:)", 512UL << 30, 12UL << 30)],
            At));

        Assert.Equal("72%", RailCardText.Headline(RailItem.Disk, sample));
        Assert.Equal("Read 16 MB/s · Write 0 B/s", RailCardText.Line(RailItem.Disk, sample));
    }

    [Fact]
    public void A_missing_write_counter_reads_as_a_dash_and_not_as_zero()
    {
        var sample = Sample(disk: new DiskSample(
            MetricReading.Of(30),
            4UL * 1024 * 1024,
            null,
            [],
            At));

        Assert.Equal("Read 4 MB/s · Write —", RailCardText.Line(RailItem.Disk, sample));
    }

    [Fact]
    public void A_disk_with_neither_rate_counter_says_nothing_extra()
    {
        var sample = Sample(disk: new DiskSample(MetricReading.Of(4), null, null, [], At));

        Assert.Null(RailCardText.Line(RailItem.Disk, sample));
    }

    [Fact]
    public void An_unavailable_disk_reading_keeps_its_reason()
    {
        var sample = Sample(disk: new DiskSample(
            MetricReading.Unavailable("the disk counters could not be opened"),
            null,
            null,
            [],
            At));

        Assert.Equal("—", RailCardText.Headline(RailItem.Disk, sample));
        Assert.Equal(
            "the disk counters could not be opened",
            RailCardText.Line(RailItem.Disk, sample));
    }

    [Fact]
    public void A_charging_battery_says_charging()
    {
        var sample = Sample(battery: new BatterySample(
            Present: true,
            Percent: 64,
            Charging: true,
            Remaining: TimeSpan.FromMinutes(41)));

        Assert.Equal("64%", RailCardText.Headline(RailItem.Battery, sample));
        Assert.Equal("Charging", RailCardText.Line(RailItem.Battery, sample));
    }

    [Fact]
    public void A_battery_that_is_not_charging_makes_no_claim_about_the_power_source()
    {
        var sample = Sample(battery: new BatterySample(
            Present: true,
            Percent: 40,
            Charging: false,
            Remaining: TimeSpan.FromMinutes(150)));

        Assert.Equal("40%", RailCardText.Headline(RailItem.Battery, sample));
        Assert.Null(RailCardText.Line(RailItem.Battery, sample));
    }

    [Fact]
    public void A_machine_with_no_battery_says_so_instead_of_showing_a_zero()
    {
        var sample = Sample();

        Assert.Equal("—", RailCardText.Headline(RailItem.Battery, sample));
        Assert.Equal("No battery on this machine", RailCardText.Line(RailItem.Battery, sample));
    }

    private static MemorySnapshot Memory(ulong total, ulong available) => new()
    {
        TotalPhysicalBytes = total,
        AvailablePhysicalBytes = available,
        CommitLimitBytes = total,
        CommitChargeBytes = available,
        CapturedAt = At,
    };

    private static RailSample Sample(
        CpuSample? cpu = null,
        GpuSample? gpu = null,
        MemorySnapshot? memory = null,
        DiskSample? disk = null,
        BatterySample? battery = null) => new(
            cpu ?? new CpuSample(MetricReading.Of(42), [], At),
            gpu ?? new GpuSample(MetricReading.Of(10), [], null, null, At),
            memory ?? Memory(total: 16UL << 30, available: 8UL << 30),
            disk ?? new DiskSample(MetricReading.Of(5), 0, 0, [], At),
            battery,
            null,
            At);
}
