using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// The undocumented NT call the memory operations are built on.
/// </summary>
/// <remarks>
/// <para>
/// <c>NtSetSystemInformation</c> is not a documented API. It is the call the Windows
/// memory manager exposes for exactly these requests, and it is what the programs this
/// one replaces use. Each information class it is called with is declared in
/// <see cref="SystemInformationClass"/> so the numbers appear once in the code.
/// </para>
/// <para>
/// It returns an NTSTATUS, not a Win32 error. That distinction matters: the status is
/// the result, and reading the thread's last error instead reports whatever unrelated
/// call happened to fail earlier. Callers here use the return value.
/// </para>
/// </remarks>
internal static partial class NativeSystemInformationMethods
{
    [LibraryImport("ntdll.dll", EntryPoint = "NtSetSystemInformation")]
    internal static partial int NtSetSystemInformation(
        int systemInformationClass,
        IntPtr systemInformation,
        int systemInformationLength);
}

/// <summary>
/// Information classes passed to <c>NtSetSystemInformation</c>.
/// </summary>
internal static class SystemInformationClass
{
    /// <summary>Takes a <see cref="SystemMemoryListCommand"/>.</summary>
    internal const int SystemMemoryListInformation = 80;

    /// <summary>Takes a <see cref="SystemFileCacheInformation64"/>.</summary>
    internal const int SystemFileCacheInformation = 21;

    /// <summary>Takes a <see cref="MemoryCombineInformationEx"/>.</summary>
    internal const int SystemCombinePhysicalMemoryInformation = 130;

    /// <summary>Takes no buffer.</summary>
    internal const int SystemRegistryReconciliationInformation = 155;
}

/// <summary>
/// Commands for <see cref="SystemInformationClass.SystemMemoryListInformation"/>.
/// </summary>
internal static class SystemMemoryListCommand
{
    internal const int MemoryEmptyWorkingSets = 2;
    internal const int MemoryFlushModifiedList = 3;
    internal const int MemoryPurgeStandbyList = 4;
    internal const int MemoryPurgeLowPriorityStandbyList = 5;
}

/// <summary>
/// Buffer for <see cref="SystemInformationClass.SystemCombinePhysicalMemoryInformation"/>.
/// </summary>
/// <remarks>
/// Every member is zero: the request is "combine what you can", and the call fills in the
/// count. The size is what the kernel expects for this class.
/// </remarks>
// Interop structures are filled by the native call, not by this code.
#pragma warning disable CS0649
[StructLayout(LayoutKind.Sequential)]
internal struct MemoryCombineInformationEx
{
    internal IntPtr Handle;
    internal UIntPtr PagesCombined;
    internal uint Flags;
}

/// <summary>
/// Buffer for <see cref="SystemInformationClass.SystemFileCacheInformation"/>.
/// </summary>
/// <remarks>
/// The structure the kernel documents has a 4-byte page fault count as its third field and
/// ends with two more 4-byte fields. It is declared here at those widths, which makes it 64
/// bytes: the exact length the buffer should be. The source this is ported from declares all
/// nine fields as 8 bytes, and the page fault count's extra 4 bytes land in the padding this
/// structure already has, so the two closing fields are 4 bytes wider each and the buffer ends
/// 8 bytes longer than the class. A buffer at least as long as the structure is accepted, so
/// both work; this one passes the length the class actually has.
/// </remarks>
[StructLayout(LayoutKind.Sequential)]
internal struct SystemFileCacheInformation64
{
    internal UIntPtr CurrentSize;
    internal UIntPtr PeakSize;
    internal uint PageFaultCount;
    internal UIntPtr MinimumWorkingSet;
    internal UIntPtr MaximumWorkingSet;
    internal UIntPtr CurrentSizeIncludingTransitionInPages;
    internal UIntPtr PeakSizeIncludingTransitionInPages;
    internal uint TransitionRePurposeCount;
    internal uint Flags;
}
#pragma warning restore CS0649
