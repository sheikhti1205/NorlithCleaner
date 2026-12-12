using NorlithCleaner.Core.Startup;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class SignInReconciliationTests
{
    [Theory]
    [InlineData(AutoStartState.Registered, true, true)]
    [InlineData(AutoStartState.NotRegistered, false, false)]
    public async Task A_machine_that_already_matches_is_left_alone(
        AutoStartState machine,
        bool wanted,
        bool expectedRunAtLogon)
    {
        var registration = new FakeRegistration(machine);

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted, before: !wanted);

        Assert.Equal(expectedRunAtLogon, result.RunAtLogon);
        Assert.Equal(SignInProblem.None, result.Problem);
        Assert.Empty(registration.Changes);
        Assert.Equal(1, registration.ReadCount);
    }

    [Theory]
    [InlineData(AutoStartState.NotRegistered, true, true)]
    [InlineData(AutoStartState.RegisteredElsewhere, true, true)]
    [InlineData(AutoStartState.Registered, false, false)]
    [InlineData(AutoStartState.RegisteredElsewhere, false, false)]
    public async Task A_mismatched_machine_is_changed(
        AutoStartState machine,
        bool wanted,
        bool expectedRunAtLogon)
    {
        var registration = new FakeRegistration(machine);

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted, before: !wanted);

        Assert.Equal(expectedRunAtLogon, result.RunAtLogon);
        Assert.Equal(SignInProblem.None, result.Problem);
        Assert.Equal([wanted], registration.Changes);
    }

    [Fact]
    public async Task An_unreadable_machine_leaves_the_saved_choice_alone()
    {
        // Nothing is scripted, so the first read fails: the machine cannot be seen at all.
        var registration = new FakeRegistration();

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted: true, before: false);

        Assert.False(result.RunAtLogon);
        Assert.Equal(SignInProblem.MachineUnreadable, result.Problem);
        Assert.NotNull(result.Detail);
        Assert.Empty(registration.Changes);
    }

    [Fact]
    public async Task A_refused_change_stores_what_the_machine_still_reports()
    {
        // The delete fails and the task is still there, so the file has to keep saying that
        // this copy starts at sign-in rather than the "off" that was asked for.
        var registration = new FakeRegistration(AutoStartState.Registered, AutoStartState.Registered)
        {
            ChangeThrows = true,
        };

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted: false, before: false);

        Assert.True(result.RunAtLogon);
        Assert.Equal(SignInProblem.ChangeRefused, result.Problem);
        Assert.Equal([false], registration.Changes);
        Assert.Equal(2, registration.ReadCount);
    }

    [Fact]
    public async Task A_failed_change_that_reached_the_wanted_state_is_not_a_refusal()
    {
        // A command can report failure after doing its work. The fresh read is what decides,
        // so the file keeps the state that is real and no error is claimed.
        var registration = new FakeRegistration(AutoStartState.Registered, AutoStartState.NotRegistered)
        {
            ChangeThrows = true,
        };

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted: false, before: true);

        Assert.False(result.RunAtLogon);
        Assert.Equal(SignInProblem.None, result.Problem);
        Assert.Null(result.Detail);
    }

    [Fact]
    public async Task A_refused_change_and_a_failed_reread_restore_the_saved_choice()
    {
        var registration = new FakeRegistration(AutoStartState.Registered)
        {
            ChangeThrows = true,
        };

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted: false, before: true);

        Assert.True(result.RunAtLogon);
        Assert.Equal(SignInProblem.MachineUnreadableAfterRefusal, result.Problem);
        Assert.Equal(2, registration.ReadCount);
    }

    [Fact]
    public async Task An_entry_for_another_copy_is_not_this_copy_starting_at_sign_in()
    {
        // Turning the setting off removes an entry that points at another file, and the file
        // then says this copy does not start at sign-in, which is what the machine does.
        var registration = new FakeRegistration(AutoStartState.RegisteredElsewhere);

        var result = await SignInReconciliation.ReconcileAsync(registration, wanted: false, before: true);

        Assert.False(result.RunAtLogon);
        Assert.Equal([false], registration.Changes);
        Assert.Equal(SignInProblem.None, result.Problem);
    }

    /// <summary>A registration whose answers are scripted, one read per queued state.</summary>
    /// <remarks>
    /// A read with nothing left in the queue throws, which is how a machine that cannot be
    /// read is represented. A change throws when <see cref="ChangeThrows"/> is set; whether the
    /// machine then reports the old or the new state is decided by what is still queued, which
    /// keeps each test's sequence visible in one line.
    /// </remarks>
    private sealed class FakeRegistration : IAutoStartRegistration
    {
        private readonly Queue<AutoStartState> _reads;

        public FakeRegistration(params AutoStartState[] states) => _reads = new Queue<AutoStartState>(states);

        public List<bool> Changes { get; } = [];

        public int ReadCount { get; private set; }

        public bool ChangeThrows { get; init; }

        public ValueTask<AutoStartState> GetStateAsync(CancellationToken cancellationToken = default)
        {
            ReadCount++;

            if (_reads.Count == 0)
            {
                throw new AutoStartRegistrationException("The sign-in task could not be read.");
            }

            return ValueTask.FromResult(_reads.Dequeue());
        }

        public ValueTask SetEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
        {
            Changes.Add(enabled);

            if (ChangeThrows)
            {
                throw new AutoStartRegistrationException("The sign-in task could not be changed.");
            }

            return ValueTask.CompletedTask;
        }
    }
}
