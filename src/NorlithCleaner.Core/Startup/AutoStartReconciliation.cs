namespace NorlithCleaner.Core.Startup;

/// <summary>
/// Decides whether the sign-in registration has to be changed to reach a wanted state.
/// </summary>
public static class AutoStartReconciliation
{
    /// <summary>
    /// Whether the machine does not already do what <paramref name="wanted"/> asks for.
    /// </summary>
    /// <remarks>
    /// Compared against what the machine reports, not against a saved value: the two can
    /// disagree because the task was removed or disabled outside the program, or because the
    /// program moved and the task still points at the old file. A registration that points
    /// elsewhere is not this copy's entry, so turning the setting on replaces it and turning
    /// it off removes it.
    /// </remarks>
    public static bool NeedsChange(AutoStartState machine, bool wanted)
    {
        return wanted
            ? machine != AutoStartState.Registered
            : machine != AutoStartState.NotRegistered;
    }
}
