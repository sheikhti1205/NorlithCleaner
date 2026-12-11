using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Security;

/// <summary>
/// Win32 entry points for enabling a privilege the process already holds.
/// </summary>
/// <remarks>
/// An elevated process holds these privileges but starts with them disabled, so every
/// operation that needs one enables it first. That is a token change inside this process,
/// not another prompt.
/// </remarks>
internal static partial class NativePrivilegeMethods
{
    internal const uint TokenAdjustPrivileges = 0x0020;
    internal const uint TokenQuery = 0x0008;
    internal const uint SePrivilegeEnabled = 0x00000002;

    /// <summary>AdjustTokenPrivileges reports success but sets this error when a privilege was not assigned.</summary>
    internal const int ErrorNotAllAssigned = 1300;

    [LibraryImport("kernel32.dll", EntryPoint = "GetCurrentProcess")]
    internal static partial IntPtr GetCurrentProcess();

    [LibraryImport("advapi32.dll", SetLastError = true, EntryPoint = "OpenProcessToken")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool OpenProcessToken(IntPtr processHandle, uint desiredAccess, out IntPtr tokenHandle);

    [LibraryImport("advapi32.dll", SetLastError = true, EntryPoint = "LookupPrivilegeValueW", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool LookupPrivilegeValue(string? systemName, string name, out Luid luid);

    [LibraryImport("advapi32.dll", SetLastError = true, EntryPoint = "AdjustTokenPrivileges")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool AdjustTokenPrivileges(
        IntPtr tokenHandle,
        [MarshalAs(UnmanagedType.Bool)] bool disableAllPrivileges,
        ref TokenPrivileges newState,
        uint bufferLength,
        IntPtr previousState,
        IntPtr returnLength);

    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "CloseHandle")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool CloseHandle(IntPtr handle);
}

/// <summary>A locally unique identifier, used to name a privilege.</summary>
// Interop structures are written by the native call, not by this code.
#pragma warning disable CS0649
[StructLayout(LayoutKind.Sequential)]
internal struct Luid
{
    internal uint LowPart;
    internal int HighPart;
}

/// <summary>A single privilege and the attributes being requested for it.</summary>
[StructLayout(LayoutKind.Sequential)]
internal struct TokenPrivileges
{
    internal uint PrivilegeCount;
    internal Luid Luid;
    internal uint Attributes;
}
#pragma warning restore CS0649
