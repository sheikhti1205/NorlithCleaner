using System.Globalization;
using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Core.Operations;

/// <summary>
/// Runs a selection of memory operations, one at a time, and reports what happened.
/// </summary>
/// <remarks>
/// <para>
/// Exactly one run can be in progress. A second request is refused with
/// <see cref="CleanupAlreadyRunningException"/> instead of waiting its turn, so the same
/// operations can never overlap with themselves.
/// </para>
/// <para>
/// Operations run in the catalog's order regardless of the order they were requested in,
/// because the later ones work on memory the earlier ones release. The native calls run
/// on the thread pool, which keeps a slow operation from freezing the window.
/// </para>
/// <para>
/// Each operation is given a bounded time to return. A native call that never comes back
/// would otherwise hold the run's gate for the life of the process and refuse every later
/// run, which is the "Optimize gets stuck" failure mode reported against the upstream
/// program. The run stops waiting, records that operation as failed, and carries on.
/// </para>
/// <para>
/// A call that was given up on is still inside Windows, and it cannot be cancelled. Starting
/// the same operation again while that call is out would put a second call on top of it, and
/// repeating that would leave one thread running for every attempt. So an
/// operation whose earlier call has not returned is refused in a later run, by name, until
/// that call comes back. Other operations are unaffected: the run is refused only when the
/// selection contains one of those operations, and the refusal says which.
/// </para>
/// </remarks>
public sealed class CleanupCoordinator : IDisposable
{
    /// <summary>How long one operation is given to return before the run gives up on it.</summary>
    public static readonly TimeSpan DefaultOperationTimeout = TimeSpan.FromSeconds(60);

    private readonly IMemorySnapshotProvider _snapshots;
    private readonly IMemoryOperationExecutor _executor;
    private readonly TimeProvider _time;
    private readonly TimeSpan _operationTimeout;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private readonly object _outstandingLock = new();

    /// <summary>Calls that were given up on and may still be running inside Windows.</summary>
    private readonly Dictionary<MemoryOperation, Task> _outstanding = [];

    private bool _disposed;

    /// <summary>Creates a coordinator.</summary>
    /// <param name="snapshots">Reads memory before and after the run.</param>
    /// <param name="executor">Performs the individual operations.</param>
    /// <param name="time">Supplies timestamps and elapsed time.</param>
    /// <param name="operationTimeout">
    /// How long one operation is given to return. Null uses
    /// <see cref="DefaultOperationTimeout"/>.
    /// </param>
    public CleanupCoordinator(
        IMemorySnapshotProvider snapshots,
        IMemoryOperationExecutor executor,
        TimeProvider time,
        TimeSpan? operationTimeout = null)
    {
        ArgumentNullException.ThrowIfNull(snapshots);
        ArgumentNullException.ThrowIfNull(executor);
        ArgumentNullException.ThrowIfNull(time);

        _snapshots = snapshots;
        _executor = executor;
        _time = time;
        _operationTimeout = operationTimeout ?? DefaultOperationTimeout;

        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(_operationTimeout, TimeSpan.Zero);
    }

    /// <summary>Whether a run is in progress right now.</summary>
    public bool IsRunning => !_disposed && _gate.CurrentCount == 0;

    /// <summary>
    /// Runs the selected operations and returns the report.
    /// </summary>
    /// <param name="operations">The operations to run. Duplicates run once.</param>
    /// <param name="cancellationToken">
    /// Checked before the run and before each operation. Cancelling part-way stops the run
    /// and no report is produced.
    /// </param>
    /// <param name="progress">
    /// Reported before the first operation, before each operation, and before the final
    /// memory reading. Null when nobody is listening.
    /// </param>
    /// <exception cref="ArgumentNullException"><paramref name="operations"/> is null.</exception>
    /// <exception cref="ArgumentException">The selection is empty.</exception>
    /// <exception cref="ArgumentOutOfRangeException">
    /// The selection contains a value that is not a declared operation.
    /// </exception>
    /// <exception cref="CleanupAlreadyRunningException">
    /// A run is already in progress, or the selection contains an operation whose earlier
    /// call has still not returned.
    /// </exception>
    /// <exception cref="MemorySnapshotUnavailableException">
    /// Memory could not be read before or after the run.
    /// </exception>
    /// <exception cref="OperationCanceledException">The run was cancelled.</exception>
    public async Task<CleanupReport> RunAsync(
        IReadOnlyList<MemoryOperation> operations,
        IProgress<CleanupProgress>? progress = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(operations);

        if (operations.Count == 0)
        {
            throw new ArgumentException("Select at least one operation to run.", nameof(operations));
        }

        var ordered = MemoryOperationCatalog.InExecutionOrder(operations);

        if (!await _gate.WaitAsync(0, cancellationToken).ConfigureAwait(false))
        {
            throw new CleanupAlreadyRunningException();
        }

        try
        {
            RefuseEarlierCallsThatNeverReturned(ordered);

            return await RunCoreAsync(ordered, progress, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>
    /// Refuses a run that would start an operation whose earlier call has not returned.
    /// </summary>
    /// <remarks>
    /// The message names the operations instead of saying a cleanup is running, because none
    /// is: the earlier run ended, and what is still out there is one native call that was
    /// given up on. A user who reads "a cleanup is already running" would wait for a report
    /// that is never coming.
    /// </remarks>
    private void RefuseEarlierCallsThatNeverReturned(IReadOnlyList<MemoryOperation> ordered)
    {
        List<string>? names = null;

        lock (_outstandingLock)
        {
            foreach (var operation in ordered)
            {
                if (_outstanding.TryGetValue(operation, out var call) && !call.IsCompleted)
                {
                    (names ??= []).Add(MemoryOperationCatalog.GetInfo(operation).DisplayName);
                }
            }
        }

        if (names is null)
        {
            return;
        }

        throw new CleanupAlreadyRunningException(
            "An earlier call has not returned yet: "
            + string.Join(", ", names)
            + ". Running it again while that call is still inside Windows would pile a second one on top of it. Try again in a moment.");
    }

    /// <summary>Releases the gate used to keep runs apart.</summary>
    /// <remarks>
    /// A run in flight is left alone. Pulling the gate out from under it would make the
    /// release at the end of the run throw, and an exception raised while the window is
    /// closing is exactly the kind of crash that looks like the program failed on exit.
    /// The gate is only a semaphore, so leaving it to be collected costs nothing.
    /// </remarks>
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        GC.SuppressFinalize(this);

        // Read from the gate itself. Asking IsRunning here would answer no, because it
        // treats a disposed coordinator as idle and the line above just disposed it.
        if (_gate.CurrentCount == 0)
        {
            return;
        }

        _gate.Dispose();
    }

    private async Task<CleanupReport> RunCoreAsync(
        IReadOnlyList<MemoryOperation> ordered,
        IProgress<CleanupProgress>? progress,
        CancellationToken cancellationToken)
    {
        var startedAt = _time.GetUtcNow();

        progress?.Report(new CleanupProgress
        {
            Stage = CleanupStage.Preparing,
            Position = 0,
            Total = ordered.Count,
        });

        var before = await _snapshots.GetSnapshotAsync(cancellationToken).ConfigureAwait(false);

        var outcomes = new List<OperationOutcome>(ordered.Count);

        for (var index = 0; index < ordered.Count; index++)
        {
            cancellationToken.ThrowIfCancellationRequested();

            var operation = ordered[index];

            progress?.Report(new CleanupProgress
            {
                Stage = CleanupStage.Running,
                Position = index,
                Total = ordered.Count,
                Operation = operation,
            });

            var startedTimestamp = _time.GetTimestamp();

            var outcome = await RunOneAsync(operation, cancellationToken).ConfigureAwait(false);

            outcomes.Add(outcome with
            {
                Operation = operation,
                Duration = _time.GetElapsedTime(startedTimestamp),
            });
        }

        progress?.Report(new CleanupProgress
        {
            Stage = CleanupStage.Finishing,
            Position = ordered.Count,
            Total = ordered.Count,
        });

        var after = await _snapshots.GetSnapshotAsync(cancellationToken).ConfigureAwait(false);

        return new CleanupReport
        {
            Before = before,
            After = after,
            Outcomes = outcomes.AsReadOnly(),
            StartedAt = startedAt,
            FinishedAt = _time.GetUtcNow(),
        };
    }

    /// <summary>
    /// Runs one operation on the thread pool, waiting no longer than the operation's time.
    /// </summary>
    /// <remarks>
    /// An operation that does not return is reported as a failure and left behind. The next
    /// operation starts while it may still be running inside the process: the operations are
    /// independent native calls with no shared mutable state, so overlapping one abandoned
    /// call with the next cannot corrupt the run, and refusing every later run until the
    /// program is restarted would be the worse answer. The abandoned call is recorded, so the
    /// same operation cannot be started again until it returns. A run cancelled while an
    /// operation is hung records that call the same way, before the cancellation ends the run.
    /// </remarks>
    private async Task<OperationOutcome> RunOneAsync(
        MemoryOperation operation,
        CancellationToken cancellationToken)
    {
        var execution = Task.Run(() => ExecuteGuarded(operation), CancellationToken.None);

        // The deadline is cancelled as soon as the operation returns. Left pending, one timer
        // per operation would be held by the timer queue for the full timeout, so a session
        // that runs often keeps every timer it ever created for a minute.
        using var deadlineCancellation = new CancellationTokenSource();
        var deadline = Task.Delay(_operationTimeout, _time, deadlineCancellation.Token);

        if (ReferenceEquals(await Task.WhenAny(execution, deadline).ConfigureAwait(false), execution))
        {
            await deadlineCancellation.CancelAsync().ConfigureAwait(false);

            return await execution.ConfigureAwait(false);
        }

        // The call is still inside Windows and cannot be cancelled, so it is recorded until it
        // returns, before the cancellation check below can end the run. That is what stops the
        // same operation being started again on top of it, and the same continuation takes the
        // record away and looks at the task's exception, which would otherwise surface days
        // later as an unobserved one.
        lock (_outstandingLock)
        {
            _outstanding[operation] = execution;
        }

        _ = execution.ContinueWith(
            completed =>
            {
                lock (_outstandingLock)
                {
                    if (_outstanding.TryGetValue(operation, out var tracked)
                        && ReferenceEquals(tracked, execution))
                    {
                        _ = _outstanding.Remove(operation);
                    }
                }

                _ = completed.Exception;
            },
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);

        // A cancelled run stops here rather than being mistaken for a timed-out operation. The
        // record stays until the call returns, so cancelling does not lose track of a call the
        // same way a timeout does not.
        cancellationToken.ThrowIfCancellationRequested();

        return new OperationOutcome
        {
            Operation = operation,
            Succeeded = false,
            Duration = _operationTimeout,
            FailureMessage = string.Create(
                CultureInfo.InvariantCulture,
                $"The operation did not return within {_operationTimeout.TotalSeconds:0} seconds and the run stopped waiting for it."),
        };
    }

    /// <summary>
    /// Runs one operation so that a defect in it cannot abandon the operations after it.
    /// </summary>
    /// <remarks>
    /// The executor contract says failures come back as outcomes, so this catch is a
    /// backstop for a broken implementation, not the normal path. Its message is kept,
    /// because a run that was abandoned silently is worse than one that says why.
    /// </remarks>
    private OperationOutcome ExecuteGuarded(MemoryOperation operation)
    {
        var startedTimestamp = _time.GetTimestamp();

        try
        {
            return _executor.Execute(operation);
        }
        catch (Exception exception)
        {
            // Deliberately broad: one operation must never abort the run.
            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = false,
                Duration = _time.GetElapsedTime(startedTimestamp),
                FailureMessage = exception.Message,
            };
        }
    }
}
