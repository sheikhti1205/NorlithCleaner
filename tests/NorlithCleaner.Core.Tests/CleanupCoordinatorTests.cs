using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class CleanupCoordinatorTests
{
    [Fact]
    public async Task Operations_run_in_catalog_order_regardless_of_how_they_were_requested()
    {
        var executor = new RecordingExecutor();
        using var coordinator = new CleanupCoordinator(new FixedSnapshotProvider(), executor, TimeProvider.System);

        await coordinator.RunAsync(
            [
                MemoryOperation.SystemFileCache,
                MemoryOperation.LowPriorityStandbyList,
                MemoryOperation.WorkingSets,
            ]);

        Assert.Equal(
            [
                MemoryOperation.LowPriorityStandbyList,
                MemoryOperation.WorkingSets,
                MemoryOperation.SystemFileCache,
            ],
            executor.Ran);
    }

    [Fact]
    public async Task One_failed_operation_does_not_stop_the_ones_after_it()
    {
        var executor = new RecordingExecutor
        {
            Fails = operation => operation == MemoryOperation.StandbyList,
        };

        using var coordinator = new CleanupCoordinator(new FixedSnapshotProvider(), executor, TimeProvider.System);

        var report = await coordinator.RunAsync(
            [MemoryOperation.LowPriorityStandbyList, MemoryOperation.StandbyList, MemoryOperation.WorkingSets]);

        Assert.Equal(3, report.Outcomes.Count);
        Assert.True(report.Outcomes[0].Succeeded);
        Assert.False(report.Outcomes[1].Succeeded);
        Assert.True(report.Outcomes[2].Succeeded);
        Assert.False(report.AllSucceeded);
        Assert.Equal(3, executor.Ran.Count);
    }

    [Fact]
    public async Task An_executor_that_throws_is_recorded_as_a_failure_and_the_run_continues()
    {
        var executor = new RecordingExecutor
        {
            Throws = operation => operation == MemoryOperation.ModifiedPageList,
        };

        using var coordinator = new CleanupCoordinator(new FixedSnapshotProvider(), executor, TimeProvider.System);

        var report = await coordinator.RunAsync(
            [MemoryOperation.ModifiedPageList, MemoryOperation.SystemFileCache]);

        Assert.Equal(2, report.Outcomes.Count);
        Assert.False(report.Outcomes[0].Succeeded);
        Assert.NotNull(report.Outcomes[0].FailureMessage);
        Assert.True(report.Outcomes[1].Succeeded);
    }

    [Fact]
    public async Task A_second_run_is_refused_while_the_first_is_still_running()
    {
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        var executor = new BlockingExecutor(entered, release);

        using var coordinator = new CleanupCoordinator(new FixedSnapshotProvider(), executor, TimeProvider.System);

        var first = coordinator.RunAsync([MemoryOperation.StandbyList]);

        await entered.Task.WaitAsync(TimeSpan.FromSeconds(10));
        Assert.True(coordinator.IsRunning);

        await Assert.ThrowsAsync<CleanupAlreadyRunningException>(
            () => coordinator.RunAsync([MemoryOperation.StandbyList]));

        release.SetResult();

        var report = await first;

        Assert.Single(report.Outcomes);
        Assert.False(coordinator.IsRunning);
        Assert.Equal(1, executor.Calls);
    }

    [Fact]
    public async Task An_operation_that_does_not_return_does_not_stop_the_ones_after_it()
    {
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var executor = new BlockingFirstExecutor(release);

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System,
            TimeSpan.FromMilliseconds(200));

        try
        {
            var report = await coordinator.RunAsync(
                [MemoryOperation.StandbyList, MemoryOperation.WorkingSets]);

            var order = MemoryOperationCatalog.InExecutionOrder(
                [MemoryOperation.StandbyList, MemoryOperation.WorkingSets]);

            Assert.Equal(2, report.Outcomes.Count);

            var stalled = report.Outcomes[0];

            Assert.False(stalled.Succeeded);
            Assert.NotNull(stalled.FailureMessage);
            Assert.True(stalled.FailureMessage.Contains("did not return", StringComparison.Ordinal));
            Assert.Equal(order[1], report.Outcomes[1].Operation);
            Assert.True(report.Outcomes[1].Succeeded);
            Assert.False(coordinator.IsRunning);
        }
        finally
        {
            release.SetResult();
        }
    }

    [Fact]
    public async Task An_operation_that_does_not_return_is_reported_and_the_run_ends()
    {
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var executor = new BlockingExecutor(entered, release);

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System,
            TimeSpan.FromMilliseconds(200));

        try
        {
            var report = await coordinator.RunAsync([MemoryOperation.StandbyList]);

            Assert.Single(report.Outcomes);
            var outcome = report.Outcomes[0];

            Assert.False(outcome.Succeeded);
            Assert.NotNull(outcome.FailureMessage);
            Assert.True(outcome.FailureMessage.Contains("did not return", StringComparison.Ordinal));
            Assert.False(coordinator.IsRunning);
        }
        finally
        {
            release.SetResult();
        }
    }

    [Fact]
    public async Task An_operation_whose_call_never_returned_is_refused_until_it_does()
    {
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var executor = new BlockingFirstExecutor(release);

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System,
            TimeSpan.FromMilliseconds(200));

        try
        {
            var report = await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

            Assert.False(report.Outcomes[0].Succeeded);

            // The abandoned call is still inside the executor. Starting the same operation
            // again would put a second call on top of the one nobody is waiting for.
            var refusal = await Assert.ThrowsAsync<CleanupAlreadyRunningException>(
                () => coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]));

            Assert.Contains("Standby list, low priority", refusal.Message, StringComparison.Ordinal);

            // A different operation is not held up by it.
            var other = await coordinator.RunAsync([MemoryOperation.WorkingSets]);

            Assert.True(other.Outcomes[0].Succeeded);
        }
        finally
        {
            release.SetResult();
        }

        // The record is taken away when the call returns, so the same operation is accepted
        // again. The continuation runs on the pool, so the answer is waited for rather than
        // assumed.
        var deadline = DateTime.UtcNow.AddSeconds(10);

        while (true)
        {
            try
            {
                var again = await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

                Assert.True(again.Outcomes[0].Succeeded);
                return;
            }
            catch (CleanupAlreadyRunningException) when (DateTime.UtcNow < deadline)
            {
                await Task.Delay(20);
            }
        }
    }

    [Fact]
    public async Task A_cancelled_run_records_the_call_it_abandoned()
    {
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var executor = new BlockingExecutor(entered, release);
        using var cancellation = new CancellationTokenSource();

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(),
            executor,
            TimeProvider.System,
            TimeSpan.FromMilliseconds(200));

        try
        {
            var run = coordinator.RunAsync([MemoryOperation.StandbyList], cancellationToken: cancellation.Token);

            await entered.Task.WaitAsync(TimeSpan.FromSeconds(10));

            // The operation is inside the executor and the deadline has not passed. Cancelling
            // now ends the run at that deadline, with the call still running inside Windows.
            cancellation.Cancel();

            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => run);

            // The call the cancelled run abandoned must be tracked exactly like a timed-out one,
            // or the next run would start a second call on top of it.
            var refusal = await Assert.ThrowsAsync<CleanupAlreadyRunningException>(
                () => coordinator.RunAsync([MemoryOperation.StandbyList]));

            Assert.Contains("Standby list, all", refusal.Message, StringComparison.Ordinal);
        }
        finally
        {
            release.SetResult();
        }
    }

    [Fact]
    public async Task A_run_that_finishes_leaves_the_coordinator_usable()
    {
        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(), new RecordingExecutor(), TimeProvider.System);

        await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);
        await coordinator.RunAsync([MemoryOperation.LowPriorityStandbyList]);

        Assert.False(coordinator.IsRunning);
    }

    [Fact]
    public async Task An_empty_selection_is_rejected()
    {
        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(), new RecordingExecutor(), TimeProvider.System);

        await Assert.ThrowsAsync<ArgumentException>(
            () => coordinator.RunAsync([]));
    }

    [Fact]
    public async Task A_cancelled_run_is_stopped_before_any_operation_runs()
    {
        var executor = new RecordingExecutor();
        using var coordinator = new CleanupCoordinator(new FixedSnapshotProvider(), executor, TimeProvider.System);

        using var cancellation = new CancellationTokenSource();
        await cancellation.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => coordinator.RunAsync(
                [MemoryOperation.StandbyList],
                cancellationToken: cancellation.Token));

        Assert.Empty(executor.Ran);
        Assert.False(coordinator.IsRunning);
    }

    [Fact]
    public async Task The_report_states_the_measured_change_in_available_memory()
    {
        var provider = new FixedSnapshotProvider(available: [1_000UL, 1_800UL]);

        using var coordinator = new CleanupCoordinator(provider, new RecordingExecutor(), TimeProvider.System);

        var report = await coordinator.RunAsync([MemoryOperation.StandbyList]);

        Assert.Equal(800L, report.AvailableBytesChange);
        Assert.Equal(1_000UL, report.Before.AvailablePhysicalBytes);
        Assert.Equal(1_800UL, report.After.AvailablePhysicalBytes);
        Assert.True(report.FinishedAt >= report.StartedAt);
    }

    [Fact]
    public async Task The_report_records_when_available_memory_falls()
    {
        var provider = new FixedSnapshotProvider(available: [2_000UL, 1_500UL]);

        using var coordinator = new CleanupCoordinator(provider, new RecordingExecutor(), TimeProvider.System);

        var report = await coordinator.RunAsync([MemoryOperation.StandbyList]);

        Assert.Equal(-500L, report.AvailableBytesChange);
    }

    [Fact]
    public async Task Progress_names_each_operation_before_it_runs_and_finishes_after_the_last()
    {
        var executor = new RecordingExecutor();
        var progress = new RecordingProgress();

        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(), executor, TimeProvider.System);

        await coordinator.RunAsync(
            [MemoryOperation.WorkingSets, MemoryOperation.LowPriorityStandbyList],
            progress);

        Assert.Equal(CleanupStage.Preparing, progress.Reports[0].Stage);
        Assert.Equal(CleanupStage.Finishing, progress.Reports[^1].Stage);

        var running = progress.Reports.Where(report => report.Stage == CleanupStage.Running).ToArray();

        Assert.Equal(2, running.Length);
        Assert.Equal(MemoryOperation.LowPriorityStandbyList, running[0].Operation);
        Assert.Equal(MemoryOperation.WorkingSets, running[1].Operation);
        Assert.Equal([0, 1], running.Select(report => report.Position));
        Assert.All(running, report => Assert.Equal(2, report.Total));
    }

    [Fact]
    public async Task A_run_with_nobody_listening_still_works()
    {
        using var coordinator = new CleanupCoordinator(
            new FixedSnapshotProvider(), new RecordingExecutor(), TimeProvider.System);

        var report = await coordinator.RunAsync([MemoryOperation.StandbyList]);

        Assert.Single(report.Outcomes);
    }

    private sealed class RecordingProgress : IProgress<CleanupProgress>
    {
        public List<CleanupProgress> Reports { get; } = [];

        public void Report(CleanupProgress value) => Reports.Add(value);
    }

    private sealed class FixedSnapshotProvider : IMemorySnapshotProvider
    {
        private readonly ulong[] _available;
        private int _reads;

        public FixedSnapshotProvider(params ulong[] available)
        {
            _available = available.Length == 0 ? [1_000UL] : available;
        }

        public int Reads => _reads;

        public ValueTask<MemorySnapshot> GetSnapshotAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();

            var index = Math.Min(_reads, _available.Length - 1);
            _reads++;

            return ValueTask.FromResult(new MemorySnapshot
            {
                TotalPhysicalBytes = 16_000,
                AvailablePhysicalBytes = _available[index],
                CommitLimitBytes = 20_000,
                CommitChargeBytes = 8_000,
                CapturedAt = DateTimeOffset.UnixEpoch,
            });
        }
    }

    private sealed class RecordingExecutor : IMemoryOperationExecutor
    {
        private readonly List<MemoryOperation> _ran = [];

        public List<MemoryOperation> Ran => _ran;

        public Func<MemoryOperation, bool>? Fails { get; init; }

        public Func<MemoryOperation, bool>? Throws { get; init; }

        public OperationOutcome Execute(MemoryOperation operation)
        {
            _ran.Add(operation);

            if (Throws?.Invoke(operation) == true)
            {
                throw new InvalidOperationException("The operation failed.");
            }

            var failed = Fails?.Invoke(operation) == true;

            return new OperationOutcome
            {
                Operation = operation,
                Succeeded = !failed,
                Duration = TimeSpan.Zero,
                NativeErrorCode = failed ? 5 : 0,
                FailureMessage = failed ? "Access is denied." : null,
            };
        }
    }

    /// <summary>Blocks the first call until released, then succeeds, so a run can carry on.</summary>
    private sealed class BlockingFirstExecutor : IMemoryOperationExecutor
    {
        private readonly TaskCompletionSource _release;
        private int _calls;

        public BlockingFirstExecutor(TaskCompletionSource release)
        {
            _release = release;
        }

        public OperationOutcome Execute(MemoryOperation operation)
        {
            if (Interlocked.Increment(ref _calls) == 1)
            {
                _release.Task.GetAwaiter().GetResult();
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

        public int Calls { get; private set; }

        public OperationOutcome Execute(MemoryOperation operation)
        {
            Calls++;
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
