using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Core.Import;

/// <summary>What importing the other program's settings would change.</summary>
/// <remarks>
/// This is a preview, not an action. The user is shown what would be taken before anything
/// is written, because a settings file they cannot see the result of is not something to
/// change without asking.
/// </remarks>
public sealed record LegacyImportPreview
{
    /// <summary>The operation selection the other program had.</summary>
    public required IReadOnlyList<MemoryOperation> Operations { get; init; }

    /// <summary>Whether the other program started with Windows.</summary>
    public required bool RunAtLogon { get; init; }

    /// <summary>
    /// Settings the other program had that this one has no equivalent for, named so the
    /// user knows what will not carry over.
    /// </summary>
    public required IReadOnlyList<string> NotCarriedOver { get; init; }

    /// <summary>Whether there is anything worth importing.</summary>
    public bool IsEmpty => Operations.Count == 0;
}
