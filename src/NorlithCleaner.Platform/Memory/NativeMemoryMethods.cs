using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// Native entry points used by the memory snapshot provider.
/// </summary>
/// <remarks>
/// Source-generated interop. Every declaration here is a documented Win32 call.
/// Undocumented NT calls are added per operation, not here.
/// </remarks>
internal static partial class NativeMemoryMethods
{
    /// <summary>
    /// Fills a <see cref="MemoryStatusEx"/> with the current memory figures.
    /// </summary>
    /// <param name="lpBuffer">Structure whose <c>Length</c> member must already be set.</param>
    /// <returns><see langword="true"/> on success; otherwise inspect the last error.</returns>
    [LibraryImport("kernel32.dll", SetLastError = true, EntryPoint = "GlobalMemoryStatusEx")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool GlobalMemoryStatusEx(ref MemoryStatusEx lpBuffer);
}
