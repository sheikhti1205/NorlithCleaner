namespace NorlithCleaner.Core.Operations;

/// <summary>
/// Raised when a cleanup run is asked for while one is already in progress.
/// </summary>
/// <remarks>
/// A second request is refused rather than queued. Two runs at once would have the same
/// operations fighting each other over the same memory, and a queued run would execute
/// later against a machine state the user never agreed to. Refusing lets the caller say
/// so plainly.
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
