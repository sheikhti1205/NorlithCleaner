namespace NorlithCleaner.Core.Operations;

/// <summary>
/// Performs one memory operation and reports what happened.
/// </summary>
/// <remarks>
/// <para>
/// The method is synchronous because the underlying work is a handful of system calls
/// that either return at once or not at all. The coordinator is what moves the call off
/// the interface thread, in one place, so an implementation does not have to remember to
/// do it and two of them cannot disagree about how.
/// </para>
/// <para>
/// An expected failure must be returned as a failed <see cref="OperationOutcome"/> rather
/// than thrown, with the native status code where there is one. The coordinator also
/// guards the call, so a defect in one implementation cannot abandon the rest of the run.
/// </para>
/// </remarks>
public interface IMemoryOperationExecutor
{
    /// <summary>Runs one operation.</summary>
    /// <param name="operation">The operation to run.</param>
    /// <returns>The outcome, including the time the operation took.</returns>
    OperationOutcome Execute(MemoryOperation operation);
}
