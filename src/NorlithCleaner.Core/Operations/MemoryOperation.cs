namespace NorlithCleaner.Core.Operations;

/// <summary>
/// One unit of memory work this program can perform.
/// </summary>
/// <remarks>
/// The members are declared in the order they run: from the operation with the least
/// effect on programs that are already running to the one with the most. Settings store
/// the name, not the number, so the numbers only fix that order and can never leak into
/// a file a person reads. See <see cref="MemoryOperationCatalog"/> for what each one does
/// and how disruptive it is.
/// </remarks>
public enum MemoryOperation
{
    /// <summary>Drop only the standby pages Windows would give up first.</summary>
    LowPriorityStandbyList = 0,

    /// <summary>Drop every standby page, including the ones Windows wanted to keep.</summary>
    StandbyList = 1,

    /// <summary>Ask running programs to hand back memory they have not touched.</summary>
    WorkingSets = 2,

    /// <summary>Write pending changes out so the pages holding them can be reused.</summary>
    ModifiedPageList = 3,

    /// <summary>Merge identical physical pages that are held more than once.</summary>
    CombinedPageList = 4,

    /// <summary>Flush and release the registry data Windows keeps in memory.</summary>
    RegistryCache = 5,

    /// <summary>Flush what is waiting to be written to each fixed drive.</summary>
    ModifiedFileCache = 6,

    /// <summary>Shrink the cache Windows uses for file reads.</summary>
    SystemFileCache = 7,
}
