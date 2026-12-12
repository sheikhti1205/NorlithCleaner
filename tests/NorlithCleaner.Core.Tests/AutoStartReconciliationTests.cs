using NorlithCleaner.Core.Startup;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class AutoStartReconciliationTests
{
    [Theory]
    [InlineData(AutoStartState.NotRegistered, true, true)]
    [InlineData(AutoStartState.Registered, true, false)]
    [InlineData(AutoStartState.RegisteredElsewhere, true, true)]
    [InlineData(AutoStartState.NotRegistered, false, false)]
    [InlineData(AutoStartState.Registered, false, true)]
    [InlineData(AutoStartState.RegisteredElsewhere, false, true)]
    public void The_machine_is_changed_only_when_it_does_not_match_the_wanted_state(
        AutoStartState machine,
        bool wanted,
        bool expected)
    {
        Assert.Equal(expected, AutoStartReconciliation.NeedsChange(machine, wanted));
    }
}
