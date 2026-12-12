using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// The <c>MEMORYSTATUSEX</c> structure filled by <c>GlobalMemoryStatusEx</c>.
/// </summary>
/// <remarks>
/// Field order and types must match the Windows header exactly. All members are
/// unsigned and naturally aligned, so the structure is blittable on x64 and ARM64.
/// </remarks>
[StructLayout(LayoutKind.Sequential)]
internal struct MemoryStatusEx
{
    /// <summary>Size of the structure in bytes. Must be set before the call.</summary>
    public uint Length;

    /// <summary>Percentage of physical memory in use, as reported by Windows.</summary>
    public uint MemoryLoad;

    /// <summary>Installed physical memory in bytes.</summary>
    public ulong TotalPhysical;

    /// <summary>Physical memory currently available in bytes.</summary>
    public ulong AvailablePhysical;

    /// <summary>Committed memory limit in bytes.</summary>
    public ulong TotalPageFile;

    /// <summary>Committed memory available in bytes.</summary>
    public ulong AvailablePageFile;

    /// <summary>Address space limit for the current process in bytes.</summary>
    public ulong TotalVirtual;

    /// <summary>Free address space for the current process in bytes.</summary>
    public ulong AvailableVirtual;

    /// <summary>Reserved. Always zero on Windows 11.</summary>
    public ulong AvailableExtendedVirtual;
}
