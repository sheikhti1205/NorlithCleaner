using System.Runtime.InteropServices;

namespace NorlithCleaner;

/// <summary>The one message this program shows before it has a window.</summary>
/// <remarks>
/// Everything after startup is a page inside the app. This exists for the case where there
/// is nothing to show a page in: the machine is one the program will not run on.
/// </remarks>
internal static partial class NativeDialog
{
    private const uint IconError = 0x00000010;
    private const uint SetForeground = 0x00010000;

    /// <summary>Shows a modal message and returns when it is dismissed.</summary>
    /// <param name="text">The message.</param>
    /// <param name="caption">The title bar text.</param>
    public static void Error(string text, string caption) =>
        _ = MessageBox(0, text, caption, IconError | SetForeground);

    [LibraryImport("user32.dll", EntryPoint = "MessageBoxW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int MessageBox(nint window, string text, string caption, uint type);
}
