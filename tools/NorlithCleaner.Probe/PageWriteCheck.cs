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
/// file.
/// </summary>
/// <remarks>
/// <para>
/// The unit tests decide the rule; this decides that the page is wired to it. It registers a
/// sign-in task pointing at the published program, starts the program with its page render
/// while the settings file says the program does not start at sign-in, and reads the file
/// afterwards. The machine and the file disagree by construction, so a page that never compares
/// them leaves the file saying "no", and that is what fails here.
/// </para>
/// <para>
/// The check owns the settings file while it runs: it removes one left by an earlier build,
/// and removes its own afterwards. It also removes the task it registered, on every path.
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

        try
        {
            if (File.Exists(settingsPath))
            {
                File.Delete(settingsPath);
            }
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine(
                "page-write: the existing settings file could not be removed: " + exception.Message);
            return 2;
        }

        using var identity = WindowsIdentity.GetCurrent();
        var registration = new WindowsAutoStartRegistration(executable, identity.Name);
        var label = "[" + registration.TaskName + "] ";
        var problems = 0;

        try
        {
            await registration.SetEnabledAsync(true).ConfigureAwait(false);

            if (await registration.GetStateAsync().ConfigureAwait(false) != AutoStartState.Registered)
            {
                Console.Error.WriteLine(label + "the sign-in task was not registered, so the check cannot run");
                return 1;
            }

            var exitCode = await RenderAsync(executable, folder).ConfigureAwait(false);

            if (exitCode != 0)
            {
                // The hexadecimal form tells a window that closed itself from the code a
                // WinUI failure aborts with (0xC000027B), which no message could carry.
                Console.Error.WriteLine(
                    "page-write: the program exited with "
                    + exitCode.ToString(CultureInfo.InvariantCulture)
                    + " (0x"
                    + unchecked((uint)exitCode).ToString("X8", CultureInfo.InvariantCulture)
                    + ")");
                return 1;
            }

            if (!File.Exists(settingsPath))
            {
                Console.Error.WriteLine("page-write: the program wrote no settings file at " + settingsPath);
                return 1;
            }

            var saved = await ReadRunAtLogonAsync(settingsPath).ConfigureAwait(false);
            Console.WriteLine("page-write: file says run at logon: " + (saved ? "yes" : "no"));

            if (!saved)
            {
                Console.Error.WriteLine(
                    "page-write: the machine starts this copy at sign-in but the file still says it does not");
                Console.Error.WriteLine("page-write: the file holds: " + await File.ReadAllTextAsync(settingsPath).ConfigureAwait(false));
                problems++;
            }
        }
        finally
        {
            try
            {
                await registration.SetEnabledAsync(false).ConfigureAwait(false);
            }
            catch (AutoStartRegistrationException exception)
            {
                Console.Error.WriteLine(label + "the task could not be removed: " + exception.Message);
                problems++;
            }

            try
            {
                if (File.Exists(settingsPath))
                {
                    File.Delete(settingsPath);
                }
            }
            catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine(
                    "page-write: the settings file could not be removed: " + exception.Message);
                problems++;
            }
        }

        if (problems == 0)
        {
            Console.WriteLine("page-write: ok");
        }

        return problems == 0 ? 0 : 1;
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

    private static async Task<bool> ReadRunAtLogonAsync(string path)
    {
        var json = await File.ReadAllTextAsync(path).ConfigureAwait(false);

        using var document = JsonDocument.Parse(json);

        // The file's names are camel case; matching them loosely keeps this check about the
        // value the page wrote rather than about the spelling the serializer chose.
        foreach (var property in document.RootElement.EnumerateObject())
        {
            if (string.Equals(property.Name, "runAtLogon", StringComparison.OrdinalIgnoreCase))
            {
                return property.Value.ValueKind == JsonValueKind.True;
            }
        }

        return false;
    }
}
