namespace NorlithCleaner.Core.Startup;

/// <summary>What happened when the sign-in entry was reconciled with a wanted state.</summary>
public enum SignInProblem
{
    /// <summary>The machine does what was asked, or already did.</summary>
    None,

    /// <summary>The machine's state could not be read, so nothing was changed.</summary>
    MachineUnreadable,

    /// <summary>The machine refused the change and reported a state to store instead.</summary>
    ChangeRefused,

    /// <summary>The machine refused the change and could not be read afterwards either.</summary>
    MachineUnreadableAfterRefusal,
}

/// <summary>The sign-in setting to store after a reconciliation, and what went wrong.</summary>
/// <param name="RunAtLogon">
/// Whether this copy of the program starts when the user signs in. An entry that starts a copy
/// somewhere else is not this one, so it reads as false.
/// </param>
/// <param name="Problem">What stopped the reconciliation, or <see cref="SignInProblem.None"/>.</param>
/// <param name="Detail">What the machine said, for the message shown to the user.</param>
public sealed record SignInOutcome(
    bool RunAtLogon,
    SignInProblem Problem,
    string? Detail);

/// <summary>
/// Brings the sign-in entry in line with a wanted state and says what the settings file should
/// then hold, so the file and the machine cannot end up claiming different things.
/// </summary>
/// <remarks>
/// <para>
/// The caller writes the wanted value to the settings file first, then calls this. The result
/// is the value the file has to hold afterwards: the wanted one when the machine agreed, and
/// otherwise what the machine actually reports, so a refusal is stored as the state that is
/// real rather than as the state that was asked for.
/// </para>
/// <para>
/// The machine is read again after a refused change rather than trusted from before the
/// attempt. A change that reports failure is not proof that nothing changed: a delete can
/// remove the task and still come back with an error, and the state read before the attempt
/// would then put the old value back over a task that no longer exists.
/// </para>
/// </remarks>
public static class SignInReconciliation
{
    /// <summary>
    /// Reconciles the machine with <paramref name="wanted"/> and returns the sign-in setting to
    /// store.
    /// </summary>
    /// <param name="registration">The registration to read and change.</param>
    /// <param name="wanted">Whether the program should start at sign-in.</param>
    /// <param name="before">
    /// What the settings file held before this attempt, used when the machine cannot be read at
    /// all: a machine nobody can see is no reason to store a new claim about it.
    /// </param>
    /// <param name="cancellationToken">Cancels the work.</param>
    public static async Task<SignInOutcome> ReconcileAsync(
        IAutoStartRegistration registration,
        bool wanted,
        bool before,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(registration);

        AutoStartState machine;

        try
        {
            machine = await registration.GetStateAsync(cancellationToken).ConfigureAwait(false);
        }
        catch (AutoStartRegistrationException exception)
        {
            return new SignInOutcome(
                before,
                SignInProblem.MachineUnreadable,
                exception.Message);
        }

        if (!AutoStartReconciliation.NeedsChange(machine, wanted))
        {
            return new SignInOutcome(
                machine == AutoStartState.Registered,
                SignInProblem.None,
                null);
        }

        try
        {
            await registration.SetEnabledAsync(wanted, cancellationToken).ConfigureAwait(false);

            return new SignInOutcome(wanted, SignInProblem.None, null);
        }
        catch (AutoStartRegistrationException exception)
        {
            AutoStartState after;

            try
            {
                after = await registration.GetStateAsync(cancellationToken).ConfigureAwait(false);
            }
            catch (AutoStartRegistrationException)
            {
                return new SignInOutcome(
                    before,
                    SignInProblem.MachineUnreadableAfterRefusal,
                    exception.Message);
            }

            // The change failed but the machine may nevertheless be where it was asked to be,
            // for example when a delete removed the task and still reported an error. Only a
            // machine that is still in the wrong state is reported as a refusal.
            return AutoStartReconciliation.NeedsChange(after, wanted)
                ? new SignInOutcome(
                    after == AutoStartState.Registered,
                    SignInProblem.ChangeRefused,
                    exception.Message)
                : new SignInOutcome(
                    after == AutoStartState.Registered,
                    SignInProblem.None,
                    null);
        }
    }
}
