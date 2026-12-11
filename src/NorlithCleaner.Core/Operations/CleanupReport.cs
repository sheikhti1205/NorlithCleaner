using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Core.Operations;

/// <summary>
/// The record of one cleanup run: what memory looked like before and after, and what
/// happened to each operation.
/// </summary>
/// <remarks>
/// This is what the window reports from. It states the measured change rather than a
/// verdict, because a memory figure moving is not the same thing as a program running
/// faster.
/// </remarks>
public sealed record CleanupReport
{
    /// <summary>Memory as measured immediately before the first operation ran.</summary>
    public required MemorySnapshot Before { get; init; }

    /// <summary>Memory as measured immediately after the last operation finished.</summary>
    public required MemorySnapshot After { get; init; }

    /// <summary>One entry per operation that was attempted, in the order they ran.</summary>
    public required IReadOnlyList<OperationOutcome> Outcomes { get; init; }

    /// <summary>When the run started.</summary>
    public required DateTimeOffset StartedAt { get; init; }

    /// <summary>When the last operation finished.</summary>
    public required DateTimeOffset FinishedAt { get; init; }

    /// <summary>
    /// The change in available physical memory, in bytes.
    /// </summary>
    /// <remarks>
    /// Positive means more memory was available afterwards. It is signed because the
    /// figure can fall: other programs keep allocating while the operations run, and an
    /// operation can move memory without returning it to the available pool.
    /// </remarks>
    public long AvailableBytesChange =>
        (long)After.AvailablePhysicalBytes - (long)Before.AvailablePhysicalBytes;

    /// <summary>How long the whole run took.</summary>
    public TimeSpan Duration => FinishedAt - StartedAt;

    /// <summary>Whether every operation that ran succeeded.</summary>
    public bool AllSucceeded
    {
        get
        {
            foreach (var outcome in Outcomes)
            {
                if (!outcome.Succeeded)
                {
                    return false;
                }
            }

            return true;
        }
    }
}
