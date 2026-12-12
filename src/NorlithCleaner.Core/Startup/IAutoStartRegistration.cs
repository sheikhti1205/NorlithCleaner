namespace NorlithCleaner.Core.Startup;

/// <summary>
/// Whether the program is registered to start when the user signs in.
/// </summary>
public enum AutoStartState
{
    /// <summary>Nothing starts the program at sign-in.</summary>
    NotRegistered,

    /// <summary>Registration exists and points at the program that is running now.</summary>
    Registered,

    /// <summary>
    /// Registration exists but points at a different file, which happens when the program
    /// is moved or run from a new place after the setting was turned on.
    /// </summary>
    RegisteredElsewhere,
}

/// <summary>
/// The registration that makes the program start at sign-in, elevated and without a
/// prompt.
/// </summary>
/// <remarks>
/// The registration runs the program with the highest privileges available to the user, so
/// signing in does not raise a permission prompt. It is a per-user registration: it applies
/// to the account that turned it on and nothing else on the machine.
/// </remarks>
public interface IAutoStartRegistration
{
    /// <summary>Reads the current state without changing anything.</summary>
    /// <exception cref="AutoStartRegistrationException">
    /// The state could not be read. A state that cannot be read is never reported as
    /// <see cref="AutoStartState.NotRegistered"/>: a caller must be able to tell "nothing is
    /// registered" from "something is registered and could not be seen".
    /// </exception>
    ValueTask<AutoStartState> GetStateAsync(CancellationToken cancellationToken = default);

    /// <summary>Turns the registration on or off.</summary>
    /// <exception cref="AutoStartRegistrationException">The change could not be made.</exception>
    ValueTask SetEnabledAsync(bool enabled, CancellationToken cancellationToken = default);
}

/// <summary>Raised when the sign-in registration could not be read or changed.</summary>
public sealed class AutoStartRegistrationException : Exception
{
    /// <summary>Creates the exception with a message.</summary>
    public AutoStartRegistrationException(string message)
        : base(message)
    {
    }

    /// <summary>Creates the exception with a message and an inner exception.</summary>
    public AutoStartRegistrationException(string message, Exception innerException)
        : base(message, innerException)
    {
    }

    /// <summary>Creates the exception with no message.</summary>
    public AutoStartRegistrationException()
    {
    }
}
