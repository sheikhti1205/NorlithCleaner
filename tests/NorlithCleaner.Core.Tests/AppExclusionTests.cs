using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class AppExclusionTests
{
    [Theory]
    [InlineData("Code", "Code")]
    [InlineData("Code.exe", "Code")]
    [InlineData("Code", "Code.exe")]
    [InlineData("Code.exe", "Code.exe")]
    [InlineData("code", "CODE")]
    [InlineData("CODE.EXE", "code.exe")]
    [InlineData("CoDe.Exe", "cOdE")]
    [InlineData("  Code.exe  ", "  Code  ")]
    [InlineData("Code.exe", "  Code.exe  ")]
    public void The_extension_is_optional_on_either_side_and_case_is_ignored(string processName, string excluded) =>
        Assert.True(AppExclusion.Matches(processName, [excluded]));

    [Theory]
    [InlineData("Code", "Cursor")]
    [InlineData("Code.exe", "Codex")]
    [InlineData("Chrome", "Chrome.exe.bak")]
    [InlineData("Chrome", "Chrom")]
    public void A_different_name_does_not_match(string processName, string excluded) =>
        Assert.False(AppExclusion.Matches(processName, [excluded]));

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData(" ")]
    [InlineData("   ")]
    [InlineData("\t")]
    public void A_missing_process_name_never_matches(string? processName) =>
        Assert.False(AppExclusion.Matches(processName, ["Code"]));

    [Fact]
    public void An_empty_list_never_matches() =>
        Assert.False(AppExclusion.Matches("Code", []));

    [Fact]
    public void A_missing_list_never_matches() =>
        Assert.False(AppExclusion.Matches("Code", null!));

    [Theory]
    [InlineData("")]
    [InlineData(" ")]
    [InlineData("   ")]
    [InlineData("\t")]
    [InlineData(".exe")]
    [InlineData("  .exe  ")]
    public void A_blank_listed_entry_never_matches(string entry) =>
        Assert.False(AppExclusion.Matches("Code", ["Cursor", entry]));

    [Fact]
    public void Any_listed_name_matches_wherever_it_sits_in_the_list() =>
        Assert.True(AppExclusion.Matches("mspaint", ["Code", "SnippingTool", "mspaint"]));

    [Fact]
    public void A_process_name_of_only_the_extension_matches_nothing() =>
        Assert.False(AppExclusion.Matches(".exe", ["Code", ".exe"]));

    [Fact]
    public void Surrounding_whitespace_on_the_listed_entry_is_ignored() =>
        Assert.True(AppExclusion.Matches("Code.exe", ["\t Code \t"]));
}
