namespace NorlithCleaner.Core.Operations;

/// <summary>Which part of a cleanup run is happening.</summary>
public enum CleanupStage
{
    /// <summary>Memory is being read before the first operation.</summary>
    Preparing,

    /// <summary>An operation is about to run.</summary>
    Running,

    /// <summary>Every operation has run and memory is being read again.</summary>
    Finishing,
}

/// <summary>
/// One progress report from a cleanup run.
/// </summary>
/// <remarks>
/// The report says which operation is starting, not how far through it the program is.
/// A native memory call has no partial progress to report, so the interface shows the name
/// of the operation and how many of the selection it is, rather than a bar that would invent
/// a percentage.
/// </remarks>
public sealed record CleanupProgress
{
    /// <summary>Which part of the run this report describes.</summary>
    public required CleanupStage Stage { get; init; }

    /// <summary>Zero-based position of the operation in the selection.</summary>
    public required int Position { get; init; }

    /// <summary>How many operations the selection contains.</summary>
    public required int Total { get; init; }

    /// <summary>The operation about to run, or null when nothing is running.</summary>
    public MemoryOperation? Operation { get; init; }
}
