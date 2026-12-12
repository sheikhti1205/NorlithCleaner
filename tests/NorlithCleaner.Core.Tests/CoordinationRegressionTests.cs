using System.Diagnostics;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using Xunit;

namespace NorlithCleaner.Core.Tests;

/// <summary>
/// The failures that do not show up as a wrong answer: a run that never returns, a run that
/// cannot be started again, and a run that keeps the window spinning while it waits.
/// </summary>
/// <remarks>
/// Each test here is a regression test for the shape of the coordinator rather than for one
/// of its results. They are the ones worth keeping if everything else is ever rewritten,
/// because a coordinator that wedges takes the whole program with it.
/// </remarks>
public sealed class CoordinationRegressionTests
{
    [Fact]
    public async Task A_refused_run_returns_at_once_instead_of_waiting_for_the_first_one()
    {
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            new BlockingExecutor(entered, release),
            TimeProvider.System);

        var first = coordinator.RunAsync([MemoryOperation.StandbyList]);

        await entered.Task.WaitAsync(TimeSpan.FromSeconds(10));

        // The point is not only that the second call fails, but that it fails without
        // waiting. A gate that queues the second run would return eventually and still be
        // wrong: the person who clicked twice asked for one cleanup, not two.
        var stopwatch = Stopwatch.StartNew();

        await Assert.ThrowsAsync<CleanupAlreadyRunningException>(
            () => coordinator.RunAsync([MemoryOperation.StandbyList]));

        stopwatch.Stop();

        Assert.True(
            stopwatch.Elapsed < TimeSpan.FromSeconds(2),
            "The refused run took " + stopwatch.Elapsed + ", which means it waited.");

        release.SetResult();
        await first;
    }

    [Fact]
    public async Task A_memory_reading_that_fails_leaves_the_coordinator_usable()
    {
        using var coordinator = new CleanupCoordinator(
            new FailsOnceProvider(),
            new RecordingExecutor(),
            TimeProvider.System);

        await Assert.ThrowsAsync<MemorySnapshotUnavailableException>(
            () => coordinator.RunAsync([MemoryOperation.StandbyList]));

        Assert.False(coordinator.IsRunning);

        // The gate must be released on the failure path too. If it is not, every later
        // attempt reports "already running" forever, which is a deadlock with a friendlier
        // message. The same coordinator is reused on purpose: a fresh one would prove
        // nothing.
        var report = await coordinator.RunAsync([MemoryOperation.StandbyList]);

        Assert.Single(report.Outcomes);
        Assert.False(coordinator.IsRunning);
    }

    [Fact]
    public async Task Cancelling_during_a_run_stops_before_the_next_operation_and_frees_the_gate()
    {
        using var cancellation = new CancellationTokenSource();

        var executor = new CancellingExecutor(cancellation);
        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System);

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => coordinator.RunAsync(
                [
                    MemoryOperation.LowPriorityStandbyList,
                    MemoryOperation.StandbyList,
                    MemoryOperation.WorkingSets,
                ],
                cancellationToken: cancellation.Token));

        // The first operation was already under way when the cancellation arrived. The
        // second must not start, and the run must come back rather than finishing the list.
        Assert.Equal([MemoryOperation.LowPriorityStandbyList], executor.Ran);
        Assert.False(coordinator.IsRunning);

        // Cancellation is a normal way to stop, not a state that needs the program restarted.
        executor.Ran.Clear();

        var report = await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

        Assert.Single(report.Outcomes);
    }

    [Fact]
    public async Task A_run_that_threw_leaves_the_coordinator_usable()
    {
        var executor = new ThrowsOnceExecutor();

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System);

        var report = await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

        Assert.False(report.AllSucceeded);
        Assert.False(coordinator.IsRunning);

        var second = await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

        Assert.True(second.AllSucceeded);
    }

    [Fact]
    public async Task Disposing_during_a_run_does_not_break_the_run()
    {
        // Closing the window while a run is going disposes the coordinator. The run is on
        // the thread pool and still has to finish and release its gate; a release against a
        // disposed gate throws, and an exception raised during shutdown is a crash the user
        // sees on the way out.
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            new BlockingExecutor(entered, release),
            TimeProvider.System);

        var run = coordinator.RunAsync([MemoryOperation.StandbyList]);

        await entered.Task.WaitAsync(TimeSpan.FromSeconds(10));

        coordinator.Dispose();

        release.SetResult();

        var report = await run;

        Assert.True(report.AllSucceeded);
        Assert.Single(report.Outcomes);
    }

    private sealed class FixedSnapshotProvider : IMemorySnapshotProvider
    {
        public ValueTask<MemorySnapshot> GetSnapshotAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();

            return ValueTask.FromResult(new MemorySnapshot
            {
                TotalPhysicalBytes = 16_000,
                AvailablePhysicalBytes = 9_000,
                CommitLimitBytes = 20_000,
                CommitChargeBytes = 8_000,
                CapturedAt = DateTimeOffset.UnixEpoch,
            });
        }
    }

    private sealed class FailsOnceProvider : IMemorySnapshotProvider
    {
        private int _reads;

        public ValueTask<MemorySnapshot> GetSnapshotAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();

            if (_reads++ == 0)
            {
                throw new MemorySnapshotUnavailableException(5, "Memory could not be read.");
            }

            return ValueTask.FromResult(new MemorySnapshot
            {
                TotalPhysicalBytes = 16_000,
                AvailablePhysicalBytes = 9_000,
                CommitLimitBytes = 20_000,
                CommitChargeBytes = 8_000,
                CapturedAt = DateTimeOffset.UnixEpoch,
            });
        }
    }

    private sealed class RecordingExecutor : IMemoryOperationExecutor
    {
        public List<MemoryOperation> Ran { get; } = [];

        public OperationOutcome Execute(MemoryOperation operation)
        {
            Ran.Add(operation);

            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = true,
                Duration = TimeSpan.Zero,
            };
        }
    }

    /// <summary>Throws the first time and behaves the second, so the run after a failure is real.</summary>
    private sealed class ThrowsOnceExecutor : IMemoryOperationExecutor
    {
        private int _calls;

        public OperationOutcome Execute(MemoryOperation operation)
        {
            if (_calls++ == 0)
            {
                throw new InvalidOperationException("The operation threw.");
            }

            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = true,
                Duration = TimeSpan.Zero,
            };
        }
    }

    /// <summary>Cancels the run from inside the first operation, which is the hardest case.</summary>
    private sealed class CancellingExecutor : IMemoryOperationExecutor
    {
        private readonly CancellationTokenSource _cancellation;

        public CancellingExecutor(CancellationTokenSource cancellation)
        {
            _cancellation = cancellation;
        }

        public List<MemoryOperation> Ran { get; } = [];

        public OperationOutcome Execute(MemoryOperation operation)
        {
            Ran.Add(operation);

            if (Ran.Count == 1)
            {
                _cancellation.Cancel();
            }

            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = true,
                Duration = TimeSpan.Zero,
            };
        }
    }

    private sealed class BlockingExecutor : IMemoryOperationExecutor
    {
        private readonly TaskCompletionSource _entered;
        private readonly TaskCompletionSource _release;

        public BlockingExecutor(TaskCompletionSource entered, TaskCompletionSource release)
        {
            _entered = entered;
            _release = release;
        }

        public OperationOutcome Execute(MemoryOperation operation)
        {
            _entered.TrySetResult();
            _release.Task.GetAwaiter().GetResult();

            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = true,
                Duration = TimeSpan.Zero,
            };
        }
    }
}
