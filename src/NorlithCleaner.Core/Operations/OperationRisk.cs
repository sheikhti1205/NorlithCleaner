namespace NorlithCleaner.Core.Operations;

/// <summary>
/// How much an operation costs the programs that are already running.
/// </summary>
/// <remarks>
/// This is a cost to the user, not a measure of how much memory is released. An
/// operation marked <see cref="High"/> is not better than one marked <see cref="Low"/>;
/// it is more disruptive, and the interface says so where the choice is made.
/// </remarks>
public enum OperationRisk
{
    /// <summary>The user is unlikely to notice while it runs.</summary>
    Low,

    /// <summary>Running programs may pause briefly or reload data from disk afterwards.</summary>
    Moderate,

    /// <summary>
    /// Every running program is affected, and what is released must often be read back
    /// from disk.
    /// </summary>
    High,
}
