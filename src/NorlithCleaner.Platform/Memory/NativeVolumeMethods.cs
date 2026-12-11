using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// Win32 entry points used by the file cache operations.
/// </summary>
internal static partial class NativeVolumeMethods
{
    internal const uint GenericRead = 0x80000000;
    internal const uint GenericWrite = 0x40000000;
    internal const uint FileShareRead = 0x00000001;
    internal const uint FileShareWrite = 0x00000002;
    internal const uint OpenExisting = 3;

    /// <summary>Asks the storage stack to forget the order writes were issued in.</summary>
    internal const uint FsctlResetWriteOrder = 0x000900F8;

    /// <summary>Asks the volume to discard the cache it holds for this file.</summary>
    internal const uint FsctlDiscardVolumeCache = 0x00090054;

    /// <summary>Sets the working set of the system file cache, or flushes it.</summary>
    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "SetSystemFileCacheSize")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool SetSystemFileCacheSize(
        UIntPtr minimumFileCacheSize,
        UIntPtr maximumFileCacheSize,
        uint flags);

    /// <summary>Opens a volume such as <c>\\.\C:</c>.</summary>
    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "CreateFileW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial IntPtr CreateFile(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        IntPtr securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    /// <summary>Sends a control code to a volume handle.</summary>
    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "DeviceIoControl")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool DeviceIoControl(
        IntPtr device,
        uint ioControlCode,
        IntPtr inBuffer,
        uint inBufferSize,
        IntPtr outBuffer,
        uint outBufferSize,
        out uint bytesReturned,
        IntPtr overlapped);

    /// <summary>Writes whatever the volume still holds in memory out to the medium.</summary>
    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "FlushFileBuffers")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool FlushFileBuffers(IntPtr file);

    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "CloseHandle")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool CloseHandle(IntPtr handle);
}
