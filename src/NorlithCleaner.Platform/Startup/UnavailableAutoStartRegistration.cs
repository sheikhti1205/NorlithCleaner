using NorlithCleaner.Core.Startup;

namespace NorlithCleaner.Platform.Startup;

/// <summary>
/// Stands in for a registration that could not be created, so a missing one is reported in
/// the window rather than stopping the program from starting.
/// </summary>
/// <remarks>
/// This is reached only when the path of the running program or the name of the account
/// could not be read. The window can still be used; the Settings page shows the reason in
/// place of the sign-in state.
/// </remarks>
public sealed class UnavailableAutoStartRegistration : IAutoStartRegistration
{
    private readonly string _reason;

    /// <summary>Creates a stand-in that explains why it does nothing.</summary>
    /// <param name="reason">What went wrong, shown to the user.</param>
    public UnavailableAutoStartRegistration(string reason)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(reason);

        _reason = reason;
    }

    /// <inheritdoc />
    public ValueTask<AutoStartState> GetStateAsync(CancellationToken cancellationToken = default) =>
        throw new AutoStartRegistrationException(_reason);

    /// <inheritdoc />
    public ValueTask SetEnabledAsync(bool enabled, CancellationToken cancellationToken = default) =>
        throw new AutoStartRegistrationException(_reason);
}
