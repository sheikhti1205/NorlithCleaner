using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;

namespace NorlithCleaner.Probe;

/// <summary>
/// Starts the published program on this machine's desktop and looks at the window it shows.
/// </summary>
/// <remarks>
/// <para>
/// This is the only check that makes a window. It launches the executable the release archive
/// is built from, waits for a visible top-level window carrying the product's title, proves
/// that window answers a message, and closes it the way a close button does. A program that
/// only compiles has not passed this.
/// </para>
/// <para>
/// It then runs the program again with its own page render, which writes an image of each
/// page and a summary. The images are the evidence a person can look at; the summary is what
/// this check reads, so a page that failed to draw fails the build instead of becoming a
/// picture that nobody opened.
/// </para>
/// </remarks>
internal static partial class DesktopCheck
{
    private const string WindowTitle = "Norlith Cleaner";
    private const uint MessageClose = 0x0010;
    private const uint SendMessageBlock = 0x0001;
    private const uint SendMessageAbortIfHung = 0x0002;

    private static readonly string[] ExpectedPages =
        ["overview", "cleanup", "settings", "settings-appearance"];

    /// <summary>How long a first launch gets, including the single file's extraction.</summary>
    private static readonly TimeSpan WindowTimeout = TimeSpan.FromSeconds(120);

    /// <summary>How long the page render gets.</summary>
    private static readonly TimeSpan PagesTimeout = TimeSpan.FromSeconds(180);

    /// <summary>Runs both halves and returns the number of problems.</summary>
    /// <param name="executable">The published executable to start.</param>
    /// <param name="folder">Where the page images and their summary are written.</param>
    public static async Task<int> RunAsync(string executable, string folder)
    {
        if (!File.Exists(executable))
        {
            Console.Error.WriteLine("ui: no executable at " + executable);
            return 2;
        }

        var problems = await CheckWindowAsync(executable).ConfigureAwait(false)
            + await CheckPagesAsync(executable, folder).ConfigureAwait(false);

        return problems == 0 ? 0 : 1;
    }

    /// <summary>Starts the program, finds its window, and closes it.</summary>
    private static async Task<int> CheckWindowAsync(string executable)
    {
        Console.WriteLine("window: starting " + executable);

        Process process;

        try
        {
            process = Start(executable, arguments: null);
        }
        catch (Win32Exception exception)
        {
            Console.Error.WriteLine(
                "window: the program could not be started: " + exception.Message
                + ". This check needs a desktop and an elevated account.");
            return 1;
        }

        using (process)
        {
            try
            {
                var window = await WaitForWindowAsync(process).ConfigureAwait(false);

                if (window == 0)
                {
                    return 1;
                }

                // A window that does not answer a message is a window that has stopped
                // pumping, which is exactly the freeze the program this one replaces is
                // known for.
                if (SendMessageTimeout(
                        window,
                        0,
                        0,
                        0,
                        SendMessageBlock | SendMessageAbortIfHung,
                        5000,
                        out _) == 0)
                {
                    Console.Error.WriteLine("window: the window is visible but does not answer");
                    return 1;
                }

                Console.WriteLine("window: appeared, is visible and answers");

                if (!PostMessage(window, MessageClose, 0, 0))
                {
                    Console.Error.WriteLine("window: the close request could not be posted");
                    return 1;
                }

                if (!await WaitForExitAsync(process, TimeSpan.FromSeconds(60)).ConfigureAwait(false))
                {
                    Console.Error.WriteLine("window: the program did not exit after being closed");
                    return 1;
                }

                if (process.ExitCode != 0)
                {
                    Console.Error.WriteLine(
                        "window: the program exited with code "
                        + process.ExitCode.ToString(CultureInfo.InvariantCulture)
                        + " after being closed");
                    return 1;
                }

                Console.WriteLine("window: closed and exited with code 0");
                return 0;
            }
            finally
            {
                Kill(process);
            }
        }
    }

    /// <summary>Runs the page render and reads what it reports.</summary>
    private static async Task<int> CheckPagesAsync(string executable, string folder)
    {
        Console.WriteLine("pages: rendering into " + folder);

        if (Directory.Exists(folder))
        {
            Directory.Delete(folder, recursive: true);
        }

        Directory.CreateDirectory(folder);

        Process process;

        try
        {
            process = Start(executable, "--self-check \"" + folder + "\"");
        }
        catch (Win32Exception exception)
        {
            Console.Error.WriteLine("pages: the program could not be started: " + exception.Message);
            return 1;
        }

        using (process)
        {
            try
            {
                if (!await WaitForExitAsync(process, PagesTimeout).ConfigureAwait(false))
                {
                    Console.Error.WriteLine("pages: the program did not finish rendering");
                    return 1;
                }

                var problems = await ReadSummaryAsync(folder).ConfigureAwait(false);

                if (process.ExitCode != 0)
                {
                    Console.Error.WriteLine(
                        "pages: the render exited with code "
                        + process.ExitCode.ToString(CultureInfo.InvariantCulture));
                    problems++;
                }

                return problems;
            }
            finally
            {
                Kill(process);
            }
        }
    }

    /// <summary>Reads the render's summary and the files it should have left behind.</summary>
    private static async Task<int> ReadSummaryAsync(string folder)
    {
        var summaryPath = Path.Combine(folder, "summary.txt");

        if (!File.Exists(summaryPath))
        {
            Console.Error.WriteLine("pages: no summary was written");
            return 1;
        }

        var problems = 0;
        var rendered = new HashSet<string>(StringComparer.Ordinal);
        var succeeded = false;
        var trayReported = false;
        var trayRestartReported = false;

        // The icon is part of the product, and the runner has a shell: a build whose icon was
        // never created is a build whose notification area was never exercised. Both lines
        // are required, and an icon that was created must have come back after the restart.
        var trayAdded = false;
        var trayRestartOk = false;

        foreach (var line in await File.ReadAllLinesAsync(summaryPath).ConfigureAwait(false))
        {
            Console.WriteLine("  " + line);

            if (line.StartsWith("result=ok", StringComparison.Ordinal))
            {
                succeeded = true;
                continue;
            }

            if (line.StartsWith("tray=", StringComparison.Ordinal))
            {
                trayReported = true;
                trayAdded = line.EndsWith("added", StringComparison.Ordinal);
                continue;
            }

            if (line.StartsWith("tray-restart=", StringComparison.Ordinal))
            {
                trayRestartReported = true;
                trayRestartOk = line.EndsWith("ok", StringComparison.Ordinal);
                continue;
            }

            if (line.StartsWith("problem=", StringComparison.Ordinal))
            {
                problems++;
                continue;
            }

            if (!line.StartsWith("page=", StringComparison.Ordinal))
            {
                continue;
            }

            var fields = Fields(line);

            if (!fields.TryGetValue("page", out var name))
            {
                continue;
            }

            _ = rendered.Add(name);

            // A page is text, controls, a background and a selection indicator. A picture
            // with a handful of colours is a rectangle that drew nothing.
            if (!Number(fields, "width", minimum: 600)
                || !Number(fields, "height", minimum: 400)
                || !Number(fields, "colours", minimum: 8))
            {
                Console.Error.WriteLine("pages: " + name + " rendered too little to be a page");
                problems++;
            }
        }

        foreach (var expected in ExpectedPages)
        {
            if (!rendered.Contains(expected))
            {
                Console.Error.WriteLine("pages: " + expected + " was not rendered");
                problems++;
            }

            var image = Path.Combine(folder, expected + ".png");

            if (!File.Exists(image) || new FileInfo(image).Length < 4096)
            {
                Console.Error.WriteLine("pages: " + expected + ".png is missing or empty");
                problems++;
            }
        }

        if (!succeeded)
        {
            Console.Error.WriteLine("pages: the render did not report success");
            problems++;
        }

        // The tray lines are part of the report, not an optional extra: a summary without
        // them is a build whose icon was never checked, which is the state this replaced.
        if (!trayReported)
        {
            Console.Error.WriteLine("pages: the render did not report the notification-area icon");
            problems++;
        }
        else if (!trayAdded)
        {
            Console.Error.WriteLine("pages: the notification-area icon was not created on the runner");
            problems++;
        }

        if (!trayRestartReported)
        {
            Console.Error.WriteLine("pages: the render did not report the icon's restart recovery");
            problems++;
        }
        else if (trayAdded && !trayRestartOk)
        {
            Console.Error.WriteLine("pages: the icon did not come back after the Explorer-restart message");
            problems++;
        }

        if (problems == 0)
        {
            Console.WriteLine("pages: every page rendered");
        }

        return problems;
    }

    /// <summary>Whether a field is present and at least the stated size.</summary>
    private static bool Number(Dictionary<string, string> fields, string name, int minimum) =>
        fields.TryGetValue(name, out var text)
        && int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out var value)
        && value >= minimum;

    /// <summary>Splits one <c>key=value key=value</c> line.</summary>
    private static Dictionary<string, string> Fields(string line)
    {
        var fields = new Dictionary<string, string>(StringComparer.Ordinal);

        foreach (var part in line.Split(' ', StringSplitOptions.RemoveEmptyEntries))
        {
            var separator = part.IndexOf('=', StringComparison.Ordinal);

            if (separator > 0 && separator < part.Length - 1)
            {
                fields[part[..separator]] = part[(separator + 1)..];
            }
        }

        return fields;
    }

    /// <summary>Waits for the program's visible window and returns it, or zero.</summary>
    private static async Task<nint> WaitForWindowAsync(Process process)
    {
        var deadline = DateTime.UtcNow + WindowTimeout;

        while (DateTime.UtcNow < deadline)
        {
            if (process.HasExited)
            {
                Console.Error.WriteLine(
                    "window: the program exited before showing a window, with code "
                    + process.ExitCode.ToString(CultureInfo.InvariantCulture));
                return 0;
            }

            var candidate = FindWindow(null, WindowTitle);

            if (candidate != 0 && IsWindowVisible(candidate))
            {
                _ = GetWindowThreadProcessId(candidate, out var owner);

                // The title alone is not enough: a window left behind by an earlier run
                // would satisfy it. The process that answers is the one this check started.
                if (owner == (uint)process.Id)
                {
                    return candidate;
                }
            }

            await Task.Delay(200).ConfigureAwait(false);
        }

        Console.Error.WriteLine("window: no visible window appeared");
        return 0;
    }

    /// <summary>Waits for the process to end, and says whether it did.</summary>
    private static async Task<bool> WaitForExitAsync(Process process, TimeSpan limit)
    {
        using var cancellation = new CancellationTokenSource(limit);

        try
        {
            await process.WaitForExitAsync(cancellation.Token).ConfigureAwait(false);
            return true;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
    }

    private static Process Start(string executable, string? arguments)
    {
        var startInfo = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            WorkingDirectory = Path.GetDirectoryName(executable) ?? Environment.CurrentDirectory,
        };

        if (arguments is not null)
        {
            startInfo.Arguments = arguments;
        }

        return Process.Start(startInfo)
            ?? throw new InvalidOperationException("The program did not start.");
    }

    /// <summary>Ends a program that outlived its wait.</summary>
    private static void Kill(Process process)
    {
        try
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
            }
        }
        catch (InvalidOperationException)
        {
            // It exited between the check and the kill, which is the outcome that was wanted.
        }
        catch (Win32Exception)
        {
            // The process ended while the kill was being issued. Nothing is left to end.
        }
    }

    // FindWindow, SendMessageTimeout and PostMessage are names from the SDK headers. What
    // user32.dll actually exports is the wide-character entry point of each, and the generator
    // below does not add the W: importing the header name fails at the first call with an
    // entry point that is not in the library.

    [LibraryImport(
        "user32.dll",
        EntryPoint = "FindWindowW",
        StringMarshalling = StringMarshalling.Utf16,
        SetLastError = true)]
    private static partial nint FindWindow(string? className, string? windowName);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsWindowVisible(nint window);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial uint GetWindowThreadProcessId(nint window, out uint processId);

    [LibraryImport("user32.dll", EntryPoint = "SendMessageTimeoutW", SetLastError = true)]
    private static partial nint SendMessageTimeout(
        nint window,
        uint message,
        nint wParam,
        nint lParam,
        uint flags,
        uint timeout,
        out nint result);

    [LibraryImport("user32.dll", EntryPoint = "PostMessageW", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PostMessage(nint window, uint message, nint wParam, nint lParam);
}
