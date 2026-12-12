namespace NorlithCleaner.Core.Operations;

/// <summary>
/// What happened when one operation ran.
/// </summary>
/// <remarks>
/// A failure is a value, not an exception. One operation failing says nothing about the
/// next one, so the run records it and carries on; a failure that stopped the run would
/// leave the user with a partly cleaned machine and no statement about which part worked.
/// </remarks>
public sealed record OperationOutcome
{
    /// <summary>The operation that ran.</summary>
    public required MemoryOperation Operation { get; init; }

    /// <summary>Whether the operation completed.</summary>
    public required bool Succeeded { get; init; }

    /// <summary>How long the operation took.</summary>
    public required TimeSpan Duration { get; init; }

    /// <summary>
    /// The native status code the operation returned, or 0 when it succeeded or does not
    /// apply.
    /// </summary>
    public int NativeErrorCode { get; init; }

    /// <summary>
    /// A sentence describing the failure, or null when it succeeded.
    /// </summary>
    public string? FailureMessage { get; init; }
}
