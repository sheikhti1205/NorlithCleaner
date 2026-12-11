namespace NorlithCleaner.Core.Memory;

/// <summary>
/// Reads the current memory figures from the operating system.
/// </summary>
/// <remarks>
/// Implementations must not block the caller for longer than a single cheap system
/// call. Cancellation is honoured before the call starts, not during it.
/// </remarks>
public interface IMemorySnapshotProvider
{
    /// <summary>Takes one fresh observation.</summary>
    /// <param name="cancellationToken">Cancels the request before it starts.</param>
    /// <exception cref="MemorySnapshotUnavailableException">
    /// The operating system did not return a usable sample.
    /// </exception>
    ValueTask<MemorySnapshot> GetSnapshotAsync(CancellationToken cancellationToken = default);
}

/// <summary>Raised when a memory sample could not be taken.</summary>
public sealed class MemorySnapshotUnavailableException : Exception
{
    /// <summary>Creates the exception with the underlying native error code.</summary>
    public MemorySnapshotUnavailableException(int nativeErrorCode, string message)
        : base(message)
    {
        NativeErrorCode = nativeErrorCode;
    }

    /// <summary>The Win32 error code reported by the failing call, or 0 when not applicable.</summary>
    public int NativeErrorCode { get; }
}
