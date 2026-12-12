using NorlithCleaner.Core.Startup;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class SignInCaptureTests
{
    [Theory]
    [InlineData(AutoStartState.Registered, true)]
    [InlineData(AutoStartState.NotRegistered, false)]
    [InlineData(AutoStartState.RegisteredElsewhere, false)]
    public async Task A_machine_that_matches_the_file_writes_nothing(AutoStartState machine, bool saved)
    {
        var writes = new List<bool>();

        var result = await SignInCapture.CaptureAsync(
            new FakeRegistration(machine),
            saved,
            value =>
            {
                writes.Add(value);
                return Task.CompletedTask;
            });

        Assert.Empty(writes);
        Assert.Equal(saved, result.RunAtLogon);
        Assert.Equal(SignInCaptureProblem.None, result.Problem);
        Assert.Equal(machine, result.Machine);
    }

    [Theory]
    [InlineData(AutoStartState.Registered, false, true)]
    [InlineData(AutoStartState.NotRegistered, true, false)]
    [InlineData(AutoStartState.RegisteredElsewhere, true, false)]
    public async Task A_machine_that_disagrees_replaces_the_stored_value(
        AutoStartState machine,
        bool saved,
        bool expected)
    {
        var writes = new List<bool>();

        var result = await SignInCapture.CaptureAsync(
            new FakeRegistration(machine),
            saved,
            value =>
            {
                writes.Add(value);
                return Task.CompletedTask;
            });

        Assert.Equal([expected], writes);
        Assert.Equal(expected, result.RunAtLogon);
        Assert.Equal(SignInCaptureProblem.None, result.Problem);
    }

    [Fact]
    public async Task An_unreadable_machine_keeps_the_stored_value_and_writes_nothing()
    {
        // Nothing is scripted, so the read fails. A machine nobody can see is no reason to
        // record a new claim about it.
        var writes = new List<bool>();

        var result = await SignInCapture.CaptureAsync(
            new FakeRegistration(),
            saved: true,
            value =>
            {
                writes.Add(value);
                return Task.CompletedTask;
            });

        Assert.Empty(writes);
        Assert.True(result.RunAtLogon);
        Assert.Null(result.Machine);
        Assert.Equal(SignInCaptureProblem.MachineUnreadable, result.Problem);
        Assert.NotNull(result.Detail);
    }

    [Fact]
    public async Task A_failed_save_keeps_the_stored_value_and_reports_it()
    {
        var result = await SignInCapture.CaptureAsync(
            new FakeRegistration(AutoStartState.NotRegistered),
            saved: true,
            _ => throw new UnauthorizedAccessException("The file is read-only."));

        Assert.True(result.RunAtLogon);
        Assert.Equal(SignInCaptureProblem.SaveFailed, result.Problem);
        Assert.Equal("The file is read-only.", result.Detail);
        Assert.Equal(AutoStartState.NotRegistered, result.Machine);
    }

    /// <summary>A registration that answers one scripted read and then cannot be read.</summary>
    private sealed class FakeRegistration : IAutoStartRegistration
    {
        private readonly AutoStartState? _state;

        public FakeRegistration(AutoStartState? state = null) => _state = state;

        public ValueTask<AutoStartState> GetStateAsync(CancellationToken cancellationToken = default) =>
            _state is { } state
                ? ValueTask.FromResult(state)
                : throw new AutoStartRegistrationException("The sign-in task could not be read.");

        public ValueTask SetEnabledAsync(bool enabled, CancellationToken cancellationToken = default) =>
            throw new InvalidOperationException("A capture never changes the machine.");
    }
}
