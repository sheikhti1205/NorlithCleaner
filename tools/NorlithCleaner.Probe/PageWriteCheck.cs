using System.Diagnostics;
using System.Globalization;
using System.Security.Principal;
using System.Text.Json;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Platform.Settings;
using NorlithCleaner.Platform.Startup;

namespace NorlithCleaner.Probe;

/// <summary>
/// Proves that opening the Settings page writes the machine's sign-in answer into the settings
/// file, in both directions.
/// </summary>
/// <remarks>
/// <para>
/// The unit tests decide the rule; this decides that the page is wired to it. It runs the
/// published program with its page render twice. First a sign-in task is registered for that
/// executable while no settings file exists, so the machine says yes and the file has to be
/// written to say so. Then the task is removed while the file still says yes, so the machine
/// says no and the file has to be written back. A page that never writes fails the first half,
/// and a page that writes only once fails the second. Whether a value that already matches is
/// left unwritten is the unit tests' contract; this check is about the page being wired to it.
/// </para>
/// <para>
/// The check refuses to start on a machine that already holds a settings file or a sign-in
/// task for this account. It deletes the task and the file it created, and nothing else: on a
/// machine where somebody's real entry is already there, those deletes would be data loss, so
/// that machine is not the one this check runs on. Cleanup asks the machine whether the task is
/// there rather than trusting a flag, because a registration that fails part way through can
/// leave one behind that no later line would have recorded.
/// </para>
/// </remarks>
internal static class PageWriteCheck
{
    /// <summary>How long the program gets, including the single file's extraction.</summary>
    private static readonly TimeSpan RenderTimeout = TimeSpan.FromMinutes(3);

    /// <summary>Runs the check and returns the number of problems.</summary>
    /// <param name="executable">The published executable to register and start.</param>
    /// <param name="folder">Where the page render writes its images.</param>
    public static async Task<int> RunAsync(string executable, string folder)
    {
        if (!File.Exists(executable))
        {
            Console.Error.WriteLine("page-write: no executable at " + executable);
            return 2;
        }

        // The program compares the task's command with its own path, which is always absolute.
        // A relative path here would register a task that looks like another copy and no write
        // would happen, which is the opposite of what this check is for.
        executable = Path.GetFullPath(executable);

        var settingsPath = SettingsFileLocation.DefaultPath;

        if (File.Exists(settingsPath))
        {
            Console.Error.WriteLine(
                "page-write: a settings file is already there, and this check needs a machine "
                + "without one because it deletes the file it creates: " + settingsPath);
            return 2;
        }

        using var identity = WindowsIdentity.GetCurrent();
        var registration = new WindowsAutoStartRegistration(executable, identity.Name);
        var label = "[" + registration.TaskName + "] ";

        try
        {
            if (await registration.GetStateAsync().ConfigureAwait(false) != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine(
                    label + "a sign-in task is already registered, and this check needs a machine "
                    + "without one because it removes the task it creates");
                return 2;
            }
        }
        catch (AutoStartRegistrationException exception)
        {
            Console.Error.WriteLine(label + "the sign-in task could not be read: " + exception.Message);
            return 2;
        }

        var problems = 0;

        try
        {
            await registration.SetEnabledAsync(true).ConfigureAwait(false);

            if (await registration.GetStateAsync().ConfigureAwait(false) != AutoStartState.Registered)
            {
                Console.Error.WriteLine(label + "the sign-in task was not registered, so the check cannot run");
                return 1;
            }

            problems += await RenderAndReadAsync(
                "with the task registered", executable, folder, settingsPath, expected: true)
                .ConfigureAwait(false);

            if (problems != 0)
            {
                return 1;
            }

            await registration.SetEnabledAsync(false).ConfigureAwait(false);

            if (await registration.GetStateAsync().ConfigureAwait(false) != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine(label + "the sign-in task is still there, so the second half cannot run");
                return 1;
            }

            problems += await RenderAndReadAsync(
                "with the task removed", executable, folder, settingsPath, expected: false)
                .ConfigureAwait(false);
        }
        finally
        {
            // Asked rather than remembered: an enable that threw after the task was created
            // never reaches the line that would have recorded it, and a failed check must not
            // leave a task behind. The machine held no task for this account one line before
            // that enable, so a task here is one this check made, unless something else
            // registered one during the run — which is the risk this check takes by needing a
            // machine nobody else is using.
            try
            {
                if (await registration.GetStateAsync().ConfigureAwait(false) != AutoStartState.NotRegistered)
                {
                    await registration.SetEnabledAsync(false).ConfigureAwait(false);
                }
            }
            catch (AutoStartRegistrationException exception)
            {
                Console.Error.WriteLine(label + "the task could not be removed: " + exception.Message);
                problems++;
            }

            // The store writes a temporary file beside the settings file and moves it into
            // place, so a render killed between the two leaves both. The temporary one has the
            // settings file's name with ".tmp" on the end.
            foreach (var path in new[] { settingsPath, settingsPath + ".tmp" })
            {
                try
                {
                    if (File.Exists(path))
                    {
                        File.Delete(path);
                    }
                }
                catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
                {
                    Console.Error.WriteLine("page-write: " + path + " could not be removed: " + exception.Message);
                    problems++;
                }
            }
        }

        if (problems == 0)
        {
            Console.WriteLine("page-write: ok");
        }

        return problems == 0 ? 0 : 1;
    }

    /// <summary>Starts the program, then reads the value it left in the settings file.</summary>
    /// <param name="context">Which half of the check this is, for the log.</param>
    /// <param name="executable">The published executable.</param>
    /// <param name="folder">Where the page render writes its images.</param>
    /// <param name="settingsPath">The settings file the page writes.</param>
    /// <param name="expected">The value the file must hold afterwards.</param>
    private static async Task<int> RenderAndReadAsync(
        string context,
        string executable,
        string folder,
        string settingsPath,
        bool expected)
    {
        var exitCode = await RenderAsync(executable, folder).ConfigureAwait(false);

        if (exitCode != 0)
        {
            // The hexadecimal form tells a window that closed itself from the code a WinUI
            // failure aborts with (0xC000027B), which no message could carry.
            Console.Error.WriteLine(
                "page-write: " + context + ", the program exited with "
                + exitCode.ToString(CultureInfo.InvariantCulture)
                + " (0x"
                + unchecked((uint)exitCode).ToString("X8", CultureInfo.InvariantCulture)
                + ")");
            return 1;
        }

        if (!File.Exists(settingsPath))
        {
            Console.Error.WriteLine(
                "page-write: " + context + ", the program wrote no settings file at " + settingsPath);
            return 1;
        }

        bool? saved;

        try
        {
            saved = await ReadRunAtLogonAsync(settingsPath).ConfigureAwait(false);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or JsonException)
        {
            Console.Error.WriteLine(
                "page-write: " + context + ", the settings file could not be read: " + exception.Message);
            return 1;
        }

        if (saved is not { } value)
        {
            // The serializer always writes the key, so a file without it is not the file the
            // page wrote. Reading the absence as "no" would let the second half pass on a file
            // that says nothing.
            Console.Error.WriteLine(
                "page-write: " + context + ", the settings file records no run at logon value");
            return 1;
        }

        Console.WriteLine(
            "page-write: " + context + ", the file says run at logon: " + (value ? "yes" : "no"));

        if (value == expected)
        {
            return 0;
        }

        try
        {
            Console.Error.WriteLine(
                "page-write: " + context + ", the file should say "
                + (expected ? "yes" : "no")
                + " and it holds: "
                + await File.ReadAllTextAsync(settingsPath).ConfigureAwait(false));
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine(
                "page-write: " + context + ", and the file could not be read to show why: "
                + exception.Message);
        }

        return 1;
    }

    private static async Task<int> RenderAsync(string executable, string folder)
    {
        using var process = Process.Start(new ProcessStartInfo
        {
            FileName = executable,
            Arguments = "--self-check \"" + folder + "\"",
            UseShellExecute = false,
        })
            ?? throw new InvalidOperationException("The program could not be started.");

        using var timeout = new CancellationTokenSource(RenderTimeout);

        try
        {
            await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            process.Kill(entireProcessTree: true);
            return -1;
        }

        return process.ExitCode;
    }

    /// <summary>Reads the run-at-logon value, or null when the file does not hold one.</summary>
    /// <param name="path">The settings file.</param>
    private static async Task<bool?> ReadRunAtLogonAsync(string path)
    {
        var json = await File.ReadAllTextAsync(path).ConfigureAwait(false);

        using var document = JsonDocument.Parse(json);

        // An array or a bare value parses as JSON but is not a settings file, and enumerating it
        // would throw. It reads as no value, which the caller reports.
        if (document.RootElement.ValueKind != JsonValueKind.Object)
        {
            return null;
        }

        // The file's names are camel case; matching them loosely keeps this check about the
        // value the page wrote rather than about the spelling the serializer chose.
        foreach (var property in document.RootElement.EnumerateObject())
        {
            if (string.Equals(property.Name, "runAtLogon", StringComparison.OrdinalIgnoreCase))
            {
                return property.Value.ValueKind switch
                {
                    JsonValueKind.True => true,
                    JsonValueKind.False => false,
                    _ => null,
                };
            }
        }

        return null;
    }
}
