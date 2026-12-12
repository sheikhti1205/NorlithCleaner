namespace NorlithCleaner.Core.Operations;

/// <summary>
/// Raised when a cleanup run is refused: one is already in progress, or the run would start
/// an operation whose earlier call has not returned.
/// </summary>
/// <remarks>
/// A second request is refused rather than queued. Two runs at once would have the same
/// operations fighting each other over the same memory, and a queued run would execute
/// later against a machine state the user never agreed to. Refusing lets the caller say
/// so plainly. The same answer covers an operation that was given up on by an earlier run
/// but is still inside Windows: starting it again would put a second call on top of a
/// call nobody is waiting for.
/// </remarks>
public sealed class CleanupAlreadyRunningException : Exception
{
    /// <summary>Creates the exception with a fixed message.</summary>
    public CleanupAlreadyRunningException()
        : base("A cleanup is already running.")
    {
    }

    /// <summary>Creates the exception with a message.</summary>
    public CleanupAlreadyRunningException(string message)
        : base(message)
    {
    }

    /// <summary>Creates the exception with a message and an inner exception.</summary>
    public CleanupAlreadyRunningException(string message, Exception innerException)
        : base(message, innerException)
    {
    }
}
