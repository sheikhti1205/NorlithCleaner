using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class GpuInstanceNameTests
{
    [Fact]
    public void A_3D_instance_parses_every_field()
    {
        var parsed = GpuInstanceName.TryParse(
            "pid_1234_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_3D",
            out var name);

        Assert.True(parsed);
        Assert.Equal(1234u, name.ProcessId);
        Assert.Equal(0x00000000u, name.AdapterHigh);
        Assert.Equal(0x0000D3A0u, name.AdapterLow);
        Assert.Equal(0u, name.PhysicalAdapter);
        Assert.Equal(0u, name.Engine);
        Assert.Equal("3D", name.EngineType);
        Assert.Equal("0x00000000_0x0000D3A0", name.Luid);
    }

    [Theory]
    [InlineData("pid_42_luid_0x00000001_0x0000ABCD_phys_0_eng_3_engtype_VideoDecode", "VideoDecode")]
    [InlineData("pid_42_luid_0x00000001_0x0000ABCD_phys_0_eng_3_engtype_Compute", "Compute")]
    public void The_engine_type_is_kept_verbatim(string instance, string expected)
    {
        var parsed = GpuInstanceName.TryParse(instance, out var name);

        Assert.True(parsed);
        Assert.Equal(expected, name.EngineType);
    }

    [Theory]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("pid_x_luid_0x0")]
    [InlineData("pid_1234_luid_0x00000000_0x0000D3A0_phys_0_eng_0")]
    [InlineData("pid_1234_luid_0x00000000_0x0000D3A0_phys_0_eng_0_3D")]
    [InlineData("pid_1234_luid_0xZZZZ_0x0000D3A0_phys_0_eng_0_engtype_3D")]
    [InlineData("pid_1234_luid_0x00000000_0x0000D3A0_phys_0_eng_0_engtype_")]
    public void A_malformed_instance_is_rejected(string instance)
    {
        Assert.False(GpuInstanceName.TryParse(instance, out _));
    }

    [Fact]
    public void A_null_instance_is_rejected()
    {
        Assert.False(GpuInstanceName.TryParse(null, out _));
    }

    [Fact]
    public void Luid_uppercases_and_zero_pads_both_halves()
    {
        var name = new GpuInstanceName(1u, 0x000000ABu, 0x0000D3A0u, 0u, 0u, "3D");

        Assert.Equal("0x000000AB_0x0000D3A0", name.Luid);
    }

    [Fact]
    public void Luid_formats_lowercase_input_as_uppercase_hex()
    {
        var parsed = GpuInstanceName.TryParse(
            "pid_7_luid_0xab_0xd3a0_phys_1_eng_2_engtype_Copy",
            out var name);

        Assert.True(parsed);
        Assert.Equal("0x000000AB_0x0000D3A0", name.Luid);
    }
}
