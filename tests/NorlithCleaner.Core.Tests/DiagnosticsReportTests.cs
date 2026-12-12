using System.Globalization;
using NorlithCleaner.Core.Diagnostics;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class DiagnosticsReportTests
{
    [Fact]
    public void The_report_states_the_version_the_operating_system_and_the_selection()
    {
        var text = DiagnosticsReport.Build(Input());

        Assert.Contains("Version: 1.2.3", text, StringComparison.Ordinal);
        Assert.Contains("Build: 10.0.26100.0", text, StringComparison.Ordinal);
        Assert.Contains("Standby list, low priority", text, StringComparison.Ordinal);
        Assert.Contains("Start with Windows (saved): no", text, StringComparison.Ordinal);
    }

    [Fact]
    public void The_report_says_so_when_there_has_been_no_cleanup()
    {
        var text = DiagnosticsReport.Build(Input());

        Assert.Contains("None since the program started.", text, StringComparison.Ordinal);
    }

    [Fact]
    public void A_failed_operation_appears_with_the_code_the_call_returned()
    {
        var input = Input() with
        {
            LastRun = new CleanupReport
            {
                Before = Snapshot(available: 1_000),
                After = Snapshot(available: 1_200),
                Outcomes =
                [
                    new OperationOutcome
                    {
                        Operation = MemoryOperation.StandbyList,
                        Succeeded = false,
                        Duration = TimeSpan.FromMilliseconds(4),
                        NativeErrorCode = unchecked((int)0xC0000022),
                        FailureMessage = "The operation was refused.",
                    },
                ],
                StartedAt = DateTimeOffset.UnixEpoch,
                FinishedAt = DateTimeOffset.UnixEpoch.AddSeconds(1),
            },
        };

        var text = DiagnosticsReport.Build(input);

        Assert.Contains("Standby list, all: failed (code 0xC0000022)", text, StringComparison.Ordinal);
    }

    [Fact]
    public void The_report_leaves_out_a_failure_message_that_names_a_path()
    {
        // The report is copied to the clipboard and pasted into a report, so it promises no
        // path and no account name. An operation's own message is the field most likely to
        // carry one, and it must not reach the report even when the caller supplies it.
        var input = Input() with
        {
            LastRun = new CleanupReport
            {
                Before = Snapshot(available: 1_000),
                After = Snapshot(available: 1_200),
                Outcomes =
                [
                    new OperationOutcome
                    {
                        Operation = MemoryOperation.StandbyList,
                        Succeeded = false,
                        Duration = TimeSpan.FromMilliseconds(4),
                        NativeErrorCode = unchecked((int)0xC0000022),
                        FailureMessage = @"C:\Users\SheikhTi\AppData\Local\Norlith Cleaner\settings.json was refused.",
                    },
                ],
                StartedAt = DateTimeOffset.UnixEpoch,
                FinishedAt = DateTimeOffset.UnixEpoch.AddSeconds(1),
            },
        };

        var text = DiagnosticsReport.Build(input);

        Assert.DoesNotContain("C:\\Users", text, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("SheikhTi", text, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("Standby list, all: failed (code 0xC0000022)", text, StringComparison.Ordinal);
    }

    private static DiagnosticsInput Input() => new()
    {
        AppVersion = "1.2.3",
        OperatingSystem = "Microsoft Windows 11",
        OperatingSystemVersion = "10.0.26100.0",
        Architecture = "x64",
        RuntimeVersion = ".NET 11.0.0",
        Settings = new CleanerSettings
        {
            Operations = [MemoryOperation.LowPriorityStandbyList],
            RunAtLogon = false,
            Theme = AppTheme.System,
        },
        AutoStartState = "Not registered.",
        Memory = Snapshot(available: 8_000),
        GeneratedAt = DateTimeOffset.UnixEpoch,
    };

    private static MemorySnapshot Snapshot(ulong available) => new()
    {
        TotalPhysicalBytes = 16_000,
        AvailablePhysicalBytes = available,
        CommitLimitBytes = 20_000,
        CommitChargeBytes = 9_000,
        CapturedAt = DateTimeOffset.UnixEpoch,
    };
}
