namespace NorlithCleaner.Core.Startup;

/// <summary>What stopped the settings file from following the machine, if anything.</summary>
public enum SignInCaptureProblem
{
    /// <summary>The file and the machine now agree.</summary>
    None,

    /// <summary>The machine could not be read, so nothing was written.</summary>
    MachineUnreadable,

    /// <summary>The machine was read, but the settings file could not be written.</summary>
    SaveFailed,
}

/// <summary>
/// What the machine reports about sign-in, and what the settings file holds after comparing the
/// two.
/// </summary>
/// <param name="Machine">What the machine says, or <see langword="null"/> when it cannot be read.</param>
/// <param name="RunAtLogon">
/// The value the file holds or was just given: whether this copy of the program starts when the
/// user signs in.
/// </param>
/// <param name="Problem">What stopped the file from following the machine.</param>
/// <param name="Detail">What went wrong, for the message shown to the user.</param>
public sealed record SignInCaptureState(
    AutoStartState? Machine,
    bool RunAtLogon,
    SignInCaptureProblem Problem,
    string? Detail);

/// <summary>
/// Compares the machine's sign-in entry with the settings file and writes the machine's answer
/// back when they differ.
/// </summary>
/// <remarks>
/// <para>
/// The file records what the program was last told; the machine is what is true. An entry that
/// was deleted, disabled or replaced outside the program therefore leaves the file claiming
/// something that is no longer there, and the copied diagnostics would repeat that claim. This is
/// the comparison that closes the gap, run when the Settings page opens.
/// </para>
/// <para>
/// A machine that cannot be read is not evidence of anything, so the stored value is returned
/// unchanged and nothing is written: the page says the machine could not be read rather than
/// recording a guess. A write that fails leaves the file as it was and reports it, because the
/// alternative is a file that says something the next launch will not have.
/// </para>
/// <para>
/// Each await resumes on the caller's context, so <paramref name="save"/> runs on the thread
/// that called this method. A settings change raises an event whose subscribers touch the
/// window, so running it on a pool thread would touch XAML from the wrong one.
/// </para>
/// </remarks>
public static class SignInCapture
{
    /// <summary>
    /// Reads the machine and, when the file disagrees, saves the machine's answer through
    /// <paramref name="save"/>.
    /// </summary>
    /// <param name="registration">The registration to read.</param>
    /// <param name="saved">Whether the settings file currently says this copy starts at sign-in.</param>
    /// <param name="save">Writes the value the file should hold, and completes when it is stored.</param>
    /// <param name="cancellationToken">Cancels the work.</param>
    public static async Task<SignInCaptureState> CaptureAsync(
        IAutoStartRegistration registration,
        bool saved,
        Func<bool, Task> save,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(registration);
        ArgumentNullException.ThrowIfNull(save);

        AutoStartState machine;

        try
        {
            machine = await registration.GetStateAsync(cancellationToken).ConfigureAwait(true);
        }
        catch (AutoStartRegistrationException exception)
        {
            return new SignInCaptureState(
                null,
                saved,
                SignInCaptureProblem.MachineUnreadable,
                exception.Message);
        }

        var registered = machine == AutoStartState.Registered;

        if (registered == saved)
        {
            return new SignInCaptureState(machine, saved, SignInCaptureProblem.None, null);
        }

        try
        {
            await save(registered).ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return new SignInCaptureState(
                machine,
                saved,
                SignInCaptureProblem.SaveFailed,
                exception.Message);
        }

        return new SignInCaptureState(machine, registered, SignInCaptureProblem.None, null);
    }
}
