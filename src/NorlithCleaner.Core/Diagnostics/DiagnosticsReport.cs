using System.Globalization;
using System.Text;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Core.Diagnostics;

/// <summary>
/// Writes a description of the program's state that someone can paste into a bug report.
/// </summary>
/// <remarks>
/// <para>
/// The report is about this program and this machine, and nothing else. It deliberately
/// contains no user name, no computer name, no path with a user name in it, and no list of
/// running programs: a report that leaks those is one people stop sending, and the useful
/// part is the version, the settings and what the operations returned.
/// </para>
/// <para>
/// It is plain text rather than JSON because it is meant to be read and pasted.
/// </para>
/// </remarks>
public static class DiagnosticsReport
{
    /// <summary>Writes the report.</summary>
    /// <param name="input">The state to describe.</param>
    /// <exception cref="ArgumentNullException"><paramref name="input"/> is null.</exception>
    public static string Build(DiagnosticsInput input)
    {
        ArgumentNullException.ThrowIfNull(input);

        var culture = CultureInfo.InvariantCulture;
        var text = new StringBuilder();

        text.AppendLine("Norlith Cleaner diagnostics");
        text.AppendLine("Generated: " + input.GeneratedAt.ToUniversalTime().ToString("u", culture));
        text.AppendLine();

        text.AppendLine("Program");
        text.AppendLine("  Version: " + input.AppVersion);
        text.AppendLine("  Operating system: " + input.OperatingSystem);
        text.AppendLine("  Build: " + input.OperatingSystemVersion);
        text.AppendLine("  Architecture: " + input.Architecture);
        text.AppendLine("  Runtime: " + input.RuntimeVersion);
        text.AppendLine("  Theme: " + input.Settings.Theme);
        text.AppendLine();

        text.AppendLine("Selection");
        text.AppendLine(
            "  " + input.Settings.Operations.Count.ToString(culture) + " of "
            + MemoryOperationCatalog.All.Count.ToString(culture) + " operations");

        foreach (var operation in input.Settings.Operations)
        {
            text.AppendLine("  - " + MemoryOperationCatalog.GetInfo(operation).DisplayName);
        }

        text.AppendLine("  Start with Windows (saved): " + (input.Settings.RunAtLogon ? "yes" : "no"));
        text.AppendLine("  Sign-in registration (machine): " + input.AutoStartState);
        text.AppendLine();

        text.AppendLine("Memory at the time of this report");

        if (input.Memory is { } memory)
        {
            text.AppendLine(
                "  Total: " + MemoryDisplay.FormatBytes(memory.TotalPhysicalBytes, culture));
            text.AppendLine(
                "  In use: " + MemoryDisplay.FormatBytes(memory.UsedPhysicalBytes, culture));
            text.AppendLine(
                "  Available: " + MemoryDisplay.FormatBytes(memory.AvailablePhysicalBytes, culture));
            text.AppendLine(
                "  Committed: " + MemoryDisplay.FormatBytes(memory.CommitChargeBytes, culture)
                + " of " + MemoryDisplay.FormatBytes(memory.CommitLimitBytes, culture));
        }
        else
        {
            text.AppendLine("  Could not be read.");
        }

        text.AppendLine();

        if (input.LastRun is { } run)
        {
            text.AppendLine("Last cleanup");
            text.AppendLine(
                "  Started: " + run.StartedAt.ToUniversalTime().ToString("u", culture));
            text.AppendLine("  Took: " + Describe(run.Duration));
            text.AppendLine(
                "  Available memory: "
                + MemoryDisplay.FormatBytes(run.Before.AvailablePhysicalBytes, culture)
                + " to "
                + MemoryDisplay.FormatBytes(run.After.AvailablePhysicalBytes, culture));

            foreach (var outcome in run.Outcomes)
            {
                text.Append("  - ").Append(MemoryOperationCatalog.GetInfo(outcome.Operation).DisplayName);

                if (outcome.Succeeded)
                {
                    text.Append(": completed");
                }
                else
                {
                    text.Append(": failed");

                    if (outcome.NativeErrorCode != 0)
                    {
                        text.Append(
                            " (code 0x"
                            + outcome.NativeErrorCode.ToString("X8", culture)
                            + ")");
                    }
                }

                text.AppendLine();
            }
        }
        else
        {
            text.AppendLine("Last cleanup");
            text.AppendLine("  None since the program started.");
        }

        return text.ToString();
    }

    private static string Describe(TimeSpan duration) =>
        duration.TotalSeconds < 1
            ? duration.TotalMilliseconds.ToString("F0", CultureInfo.InvariantCulture) + " ms"
            : duration.TotalSeconds.ToString("F1", CultureInfo.InvariantCulture) + " s";
}
