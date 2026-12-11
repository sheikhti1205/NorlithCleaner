using NorlithCleaner.Core.Startup;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class SingleInstanceGuardTests
{
    private static string NewName() => "norlith-test-" + Guid.NewGuid().ToString("N");

    [Fact]
    public void The_first_copy_owns_the_name_and_a_second_one_does_not()
    {
        var name = NewName();

        using var first = new SingleInstanceGuard(name);
        using var second = new SingleInstanceGuard(name);

        Assert.True(first.IsFirstInstance);
        Assert.False(second.IsFirstInstance);
    }

    [Fact]
    public async Task A_later_launch_is_heard_by_the_copy_that_owns_the_name()
    {
        var name = NewName();

        using var first = new SingleInstanceGuard(name);
        using var second = new SingleInstanceGuard(name);

        var heard = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        first.ActivationRequested += (_, _) => heard.TrySetResult();
        first.Listen();

        second.SignalOwner();

        await heard.Task.WaitAsync(TimeSpan.FromSeconds(10));
    }

    [Fact]
    public async Task A_wait_that_times_out_is_not_a_request()
    {
        // The listener waits with a one-second timeout so it can notice disposal. That
        // timeout used to be indistinguishable from a signal, which made the window come
        // forward once a second for as long as the program ran.
        var name = NewName();

        using var first = new SingleInstanceGuard(name);

        var raised = 0;

        first.ActivationRequested += (_, _) => Interlocked.Increment(ref raised);
        first.Listen();

        await Task.Delay(TimeSpan.FromSeconds(2.5));

        Assert.Equal(0, Volatile.Read(ref raised));
    }

    [Fact]
    public void The_name_is_free_again_once_the_copy_that_owned_it_is_disposed()
    {
        var name = NewName();

        var first = new SingleInstanceGuard(name);
        Assert.True(first.IsFirstInstance);

        first.Dispose();

        using var replacement = new SingleInstanceGuard(name);

        Assert.True(replacement.IsFirstInstance);
    }

    [Fact]
    public void A_copy_that_does_not_own_the_name_cannot_listen()
    {
        var name = NewName();

        using var first = new SingleInstanceGuard(name);
        using var second = new SingleInstanceGuard(name);

        Assert.Throws<InvalidOperationException>(second.Listen);
    }
}
