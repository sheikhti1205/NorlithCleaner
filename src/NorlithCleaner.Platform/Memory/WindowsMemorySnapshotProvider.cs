using System.Runtime.InteropServices;
using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// Reads memory figures through <c>GlobalMemoryStatusEx</c>.
/// </summary>
/// <remarks>
/// This is the documented API that Task Manager and the Windows performance tooling
/// build on. It needs no privilege and no elevation, so it is safe to call on a plain
/// thread before any memory operation runs.
/// </remarks>
public sealed class WindowsMemorySnapshotProvider : IMemorySnapshotProvider
{
    /// <summary>Takes one fresh observation.</summary>
    public ValueTask<MemorySnapshot> GetSnapshotAsync(CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        return ValueTask.FromResult(Capture());
    }

    /// <summary>Takes one observation synchronously.</summary>
    /// <exception cref="MemorySnapshotUnavailableException">The native call failed.</exception>
    public static MemorySnapshot Capture()
    {
        var status = new MemoryStatusEx
        {
            Length = (uint)Marshal.SizeOf<MemoryStatusEx>(),
        };

        if (!NativeMemoryMethods.GlobalMemoryStatusEx(ref status))
        {
            var error = Marshal.GetLastPInvokeError();
            throw new MemorySnapshotUnavailableException(
                error,
                $"GlobalMemoryStatusEx failed with Win32 error {error}.");
        }

        return new MemorySnapshot
        {
            TotalPhysicalBytes = status.TotalPhysical,
            AvailablePhysicalBytes = status.AvailablePhysical,
            CommitLimitBytes = status.TotalPageFile,
            CommitChargeBytes = status.TotalPageFile > status.AvailablePageFile
                ? status.TotalPageFile - status.AvailablePageFile
                : 0UL,
            CapturedAt = DateTimeOffset.UtcNow,
        };
    }
}
