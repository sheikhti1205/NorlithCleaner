using System.Diagnostics;
using System.Security.Principal;
using System.Xml.Linq;
using NorlithCleaner.Core.Startup;

namespace NorlithCleaner.Platform.Startup;

/// <summary>
/// Registers the program to start at sign-in through a Task Scheduler task that runs with
/// the highest privileges the user has.
/// </summary>
/// <remarks>
/// <para>
/// A logon task is used rather than a Run key because a Run key entry cannot request
/// elevation: it would raise a consent prompt every time the user signed in, which is
/// exactly what this product promised not to do. A task with
/// <c>RunLevel=HighestAvailable</c> starts elevated with no prompt at all.
/// </para>
/// <para>
/// The task is per-user and is created, read and removed through <c>schtasks.exe</c>. That
/// program is present on every supported system and its exit codes and XML output are
/// documented, which is less machinery than a COM reference for three calls.
/// </para>
/// </remarks>
public sealed class WindowsAutoStartRegistration : IAutoStartRegistration
{
    /// <summary>The name the task appears under in Task Scheduler.</summary>
    public const string DefaultTaskName = "Norlith Cleaner";

    private readonly string _taskName;
    private readonly string _executablePath;
    private readonly string _userId;

    /// <summary>Creates a registration for the program at <paramref name="executablePath"/>.</summary>
    public WindowsAutoStartRegistration(string executablePath, string userId, string taskName = DefaultTaskName)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(executablePath);
        ArgumentException.ThrowIfNullOrWhiteSpace(userId);
        ArgumentException.ThrowIfNullOrWhiteSpace(taskName);

        _executablePath = executablePath;
        _userId = userId;
        _taskName = taskName;
    }

    /// <summary>
    /// Creates a registration for the program that is running now, under the account that is
    /// running it.
    /// </summary>
    public static WindowsAutoStartRegistration ForCurrentProcess(string taskName = DefaultTaskName)
    {
        var processPath = Environment.ProcessPath
            ?? throw new AutoStartRegistrationException(
                "The path of the running program could not be determined.");

        using var identity = WindowsIdentity.GetCurrent();

        var user = identity.Name;

        if (string.IsNullOrWhiteSpace(user))
        {
            throw new AutoStartRegistrationException("The current account name could not be read.");
        }

        return new WindowsAutoStartRegistration(processPath, user, taskName);
    }

    /// <inheritdoc />
    public async ValueTask<AutoStartState> GetStateAsync(CancellationToken cancellationToken = default)
    {
        var result = await RunAsync(["/Query", "/TN", _taskName, "/XML"], cancellationToken).ConfigureAwait(false);

        if (!result.Succeeded)
        {
            // A missing task is reported as a non-zero exit code, which is the normal state
            // rather than an error worth surfacing.
            return AutoStartState.NotRegistered;
        }

        return PointsAtThisProgram(result.StandardOutput)
            ? AutoStartState.Registered
            : AutoStartState.RegisteredElsewhere;
    }

    /// <inheritdoc />
    public async ValueTask SetEnabledAsync(bool enabled, CancellationToken cancellationToken = default)
    {
        if (!enabled)
        {
            var deleted = await RunAsync(["/Delete", "/TN", _taskName, "/F"], cancellationToken).ConfigureAwait(false);

            if (!deleted.Succeeded)
            {
                // Deleting something that is not there reaches the state the caller asked
                // for, so it is not reported as a failure.
                if ((await GetStateAsync(cancellationToken).ConfigureAwait(false)) == AutoStartState.NotRegistered)
                {
                    return;
                }

                throw new AutoStartRegistrationException(
                    "The sign-in task could not be removed. " + Describe(deleted));
            }

            return;
        }

        var definition = Path.Combine(Path.GetTempPath(), "norlith-task-" + Guid.NewGuid().ToString("N") + ".xml");

        try
        {
            await using (var stream = File.Create(definition))
            {
                ScheduledTaskDefinition.Write(stream, _executablePath, _userId);
            }

            var created = await RunAsync(["/Create", "/TN", _taskName, "/XML", definition, "/F"], cancellationToken)
                .ConfigureAwait(false);

            if (!created.Succeeded)
            {
                throw new AutoStartRegistrationException(
                    "The sign-in task could not be created. " + Describe(created));
            }
        }
        finally
        {
            if (File.Exists(definition))
            {
                File.Delete(definition);
            }
        }
    }

    private bool PointsAtThisProgram(string taskXml)
    {
        try
        {
            var document = XDocument.Parse(taskXml);

            var command = document
                .Descendants()
                .FirstOrDefault(element => element.Name.LocalName == "Command")
                ?.Value;

            if (string.IsNullOrWhiteSpace(command))
            {
                return false;
            }

            return string.Equals(
                command.Trim('"').Trim(),
                _executablePath.Trim('"').Trim(),
                StringComparison.OrdinalIgnoreCase);
        }
        catch (System.Xml.XmlException)
        {
            // The task exists but its definition could not be read, so it cannot be
            // confirmed to start this program.
            return false;
        }
    }

    private static string Describe(ProcessResult result)
    {
        var text = (result.StandardError + " " + result.StandardOutput).Trim();

        return text.Length == 0
            ? "schtasks exited with code " + result.ExitCode.ToString(System.Globalization.CultureInfo.InvariantCulture) + "."
            : text;
    }

    private static async Task<ProcessResult> RunAsync(string[] arguments, CancellationToken cancellationToken)
    {
        var startInfo = new ProcessStartInfo("schtasks.exe")
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };

        foreach (var argument in arguments)
        {
            startInfo.ArgumentList.Add(argument);
        }

        using var process = Process.Start(startInfo)
            ?? throw new AutoStartRegistrationException("The Task Scheduler command could not be started.");

        var output = process.StandardOutput.ReadToEndAsync(cancellationToken);
        var error = process.StandardError.ReadToEndAsync(cancellationToken);

        await process.WaitForExitAsync(cancellationToken).ConfigureAwait(false);

        return new ProcessResult(
            process.ExitCode,
            (await output.ConfigureAwait(false)).Trim(),
            (await error.ConfigureAwait(false)).Trim());
    }

    private sealed record ProcessResult(int ExitCode, string StandardOutput, string StandardError)
    {
        public bool Succeeded => ExitCode == 0;
    }
}
