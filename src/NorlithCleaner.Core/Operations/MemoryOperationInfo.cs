namespace NorlithCleaner.Core.Operations;

/// <summary>
/// What one operation does, in words a person choosing it can act on.
/// </summary>
/// <remarks>
/// The text avoids claiming a speed increase. Releasing memory changes a number; it
/// does not by itself make a program faster, and a program that needs the pages back
/// will read them from disk.
/// </remarks>
public sealed record MemoryOperationInfo
{
    /// <summary>Which operation this describes.</summary>
    public required MemoryOperation Operation { get; init; }

    /// <summary>Short name for a list row.</summary>
    public required string DisplayName { get; init; }

    /// <summary>One sentence on what the operation actually does.</summary>
    public required string Description { get; init; }

    /// <summary>How much the operation costs running programs.</summary>
    public required OperationRisk Risk { get; init; }

    /// <summary>What the user gives up by choosing it.</summary>
    public required string TradeOff { get; init; }

    /// <summary>
    /// Whether this operation is part of the selection offered on first launch.
    /// </summary>
    /// <remarks>
    /// Only the operation that costs running programs the least is on by default. The
    /// rest are available and described, but turning them on is a decision the user
    /// makes after reading what it costs.
    /// </remarks>
    public required bool SelectedByDefault { get; init; }

    /// <summary>Position in the order operations run, taken from the enum value.</summary>
    public int Order => (int)Operation;
}
