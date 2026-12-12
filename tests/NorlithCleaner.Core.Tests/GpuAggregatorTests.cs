using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class GpuAggregatorTests
{
    private const string IntelLuid = "0x00000000_0x0000D3A0";
    private const string AmdLuid = "0x00000000_0x0000AAAA";
    private const string UnknownLuid = "0x00000000_0x0000BBBB";

    private static readonly DateTimeOffset CapturedAt = DateTimeOffset.UnixEpoch;

    [Fact]
    public void Engine_use_sums_across_processes_then_takes_the_busiest_engine()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 10d),
            ("pid_200_luid_0x00000000_0x0000D3A0_phys_0_eng_1_engtype_3D", 15d),
            ("pid_300_luid_0x00000000_0x0000D3A0_phys_0_eng_2_engtype_Copy", 5d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Single(sample.Adapters);
        var adapter = sample.Adapters[0];
        Assert.Equal("Intel Arc Graphics", adapter.Name);
        Assert.Equal(IntelLuid, adapter.Luid);
        Assert.Equal(25d, adapter.Percent);
        Assert.Equal(2, adapter.Engines.Count);
        Assert.Equal("3D", adapter.Engines[0].EngineType);
        Assert.Equal(25d, adapter.Engines[0].Percent);
        Assert.Equal("Copy", adapter.Engines[1].EngineType);
        Assert.Equal(5d, adapter.Engines[1].Percent);
        Assert.True(sample.Total.Available);
        Assert.Equal(25d, sample.Total.Percent!.Value);
    }

    [Fact]
    public void The_busiest_adapter_is_the_headline()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 25d),
            ("pid_200_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D", 60d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
            (AmdLuid, "AMD Radeon"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Equal(2, sample.Adapters.Count);
        Assert.Equal(60d, sample.Adapters[0].Percent);
        Assert.Equal(25d, sample.Adapters[1].Percent);
        Assert.True(sample.Total.Available);
        Assert.Equal(60d, sample.Total.Percent!.Value);
    }

    [Fact]
    public void A_counter_above_one_hundred_clamps_to_one_hundred()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 150d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Single(sample.Adapters);
        var adapter = sample.Adapters[0];
        Assert.Equal(100d, adapter.Percent);
        Assert.Equal(100d, adapter.Engines[0].Percent);
        Assert.Equal(100d, sample.Total.Percent!.Value);
    }

    [Fact]
    public void A_malformed_instance_is_skipped_without_poisoning_the_others()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 12d),
            ("pid_x_luid_0x0", 40d),
            ("", 40d),
            ("pid_300_luid_0x00000000_0x0000D3A0_phys_0_eng_2_engtype_Copy", 7d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Single(sample.Adapters);
        var adapter = sample.Adapters[0];
        Assert.Equal(12d, adapter.Percent);
        Assert.Equal(2, adapter.Engines.Count);
        Assert.Equal(12d, sample.Total.Percent!.Value);
    }

    [Fact]
    public void No_counters_is_unavailable_with_the_explained_reason()
    {
        var counters = new List<(string Instance, double Percent)>();
        var adapters = new List<(string Luid, string Name)>();

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.False(sample.Total.Available);
        Assert.Null(sample.Total.Percent);
        Assert.Equal("this machine exposes no GPU performance counters", sample.Total.UnavailableReason);
        Assert.Empty(sample.Adapters);
        Assert.Null(sample.DedicatedUsedBytes);
        Assert.Null(sample.DedicatedBudgetBytes);
    }

    [Fact]
    public void A_wholly_unparsable_list_is_unavailable_rather_than_zero()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("not a counter", 30d),
            ("pid_x_luid_0x0", 20d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.False(sample.Total.Available);
        Assert.Equal("this machine exposes no GPU performance counters", sample.Total.UnavailableReason);
        Assert.Empty(sample.Adapters);
    }

    [Fact]
    public void An_unknown_luid_is_named_by_its_position()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 10d),
            ("pid_200_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D", 20d),
            ("pid_300_luid_0x00000000_0x0000BBBB_phys_0_eng_0_engtype_Copy", 5d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Equal(3, sample.Adapters.Count);
        Assert.Equal(AmdLuid, sample.Adapters[0].Luid);
        Assert.Equal("GPU 1", sample.Adapters[0].Name);
        Assert.Equal(UnknownLuid, sample.Adapters[1].Luid);
        Assert.Equal("GPU 2", sample.Adapters[1].Name);
        Assert.Equal(IntelLuid, sample.Adapters[2].Luid);
        Assert.Equal("Intel Arc Graphics", sample.Adapters[2].Name);
        Assert.All(sample.Adapters, adapter => Assert.False(string.IsNullOrWhiteSpace(adapter.Name)));
    }

    [Fact]
    public void A_non_finite_or_negative_percentage_is_ignored()
    {
        var counters = new List<(string Instance, double Percent)>
        {
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D", 20d),
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_1_engtype_3D", double.NaN),
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_2_engtype_Copy", -5d),
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_3_engtype_Copy", double.PositiveInfinity),
            ("pid_100_luid_0x00000000_0x0000D3A0_phys_0_eng_4_engtype_Copy", 8d),
        };
        var adapters = new List<(string Luid, string Name)>
        {
            (IntelLuid, "Intel Arc Graphics"),
        };

        var sample = GpuAggregator.Aggregate(counters, adapters, CapturedAt);

        Assert.Single(sample.Adapters);
        var adapter = sample.Adapters[0];
        Assert.Equal(20d, adapter.Percent);
        Assert.Equal(2, adapter.Engines.Count);
        Assert.Equal("3D", adapter.Engines[0].EngineType);
        Assert.Equal(20d, adapter.Engines[0].Percent);
        Assert.Equal("Copy", adapter.Engines[1].EngineType);
        Assert.Equal(8d, adapter.Engines[1].Percent);
        Assert.Equal(20d, sample.Total.Percent!.Value);
    }
}
