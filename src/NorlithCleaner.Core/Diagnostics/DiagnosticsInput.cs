using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;

namespace NorlithCleaner.Core.Diagnostics;

/// <summary>Everything a diagnostics report is built from.</summary>
/// <remarks>
/// Passed in rather than read from the machine, so the report can be tested for what it
/// contains and, more importantly, for what it must never contain.
/// </remarks>
public sealed record DiagnosticsInput
{
    /// <summary>The program's version, without a source revision suffix.</summary>
    public required string AppVersion { get; init; }

    /// <summary>The operating system as it describes itself.</summary>
    public required string OperatingSystem { get; init; }

    /// <summary>The operating system build.</summary>
    public required string OperatingSystemVersion { get; init; }

    /// <summary>The processor architecture this copy runs on.</summary>
    public required string Architecture { get; init; }

    /// <summary>The runtime the program is running on.</summary>
    public required string RuntimeVersion { get; init; }

    /// <summary>The settings in force.</summary>
    public required CleanerSettings Settings { get; init; }

    /// <summary>What the sign-in registration currently says.</summary>
    public required string AutoStartState { get; init; }

    /// <summary>The memory reading taken when the report was made.</summary>
    public MemorySnapshot? Memory { get; init; }

    /// <summary>The most recent cleanup run, if there was one.</summary>
    public CleanupReport? LastRun { get; init; }

    /// <summary>When the report was made.</summary>
    public required DateTimeOffset GeneratedAt { get; init; }
}
