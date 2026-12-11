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
/// Task Scheduler has one namespace for the whole machine, so there is one task per account
/// and its name carries the account. Two people who share a computer therefore each keep
/// their own entry, and turning it off for one of them cannot remove the other's.
/// </para>
/// <para>
/// The task is created, read and removed through <c>schtasks.exe</c>. That program is present
/// on every supported system and its exit codes and XML output are documented, which is less
/// machinery than a COM reference for three calls.
/// </para>
/// </remarks>
public sealed class WindowsAutoStartRegistration : IAutoStartRegistration
{
    /// <summary>The name the task is built from in Task Scheduler.</summary>
    public const string DefaultTaskName = "Norlith Cleaner";

    private readonly string _taskName;
    private readonly string _executablePath;
    private readonly string _userId;

    /// <summary>The name the task is registered under.</summary>
    public string TaskName => _taskName;

    /// <summary>Creates a registration for the program at <paramref name="executablePath"/>.</summary>
    /// <param name="executablePath">The program to start.</param>
    /// <param name="userId">The account to start it as.</param>
    /// <param name="taskName">The task's name, or null for the name of <paramref name="userId"/>.</param>
    public WindowsAutoStartRegistration(string executablePath, string userId, string? taskName = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(executablePath);
        ArgumentException.ThrowIfNullOrWhiteSpace(userId);

        _executablePath = executablePath;
        _userId = userId;
        _taskName = taskName ?? TaskNameFor(userId);
    }

    /// <summary>Builds the task name for one account.</summary>
    /// <remarks>
    /// A backslash in a task name means a folder to <c>schtasks</c>, so the domain is dropped
    /// and anything that would be read as a path or an argument becomes a dash. The account
    /// part is what has to be unique on one machine.
    /// </remarks>
    /// <param name="userId">The account, in <c>DOMAIN\user</c> form.</param>
    public static string TaskNameFor(string userId)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(userId);

        var separator = userId.LastIndexOf('\\');
        var account = separator >= 0 ? userId[(separator + 1)..] : userId;

        var cleaned = new string(
            account.Select(character => character is '\\' or '/' or ':' or '"' or '<' or '>' or '|' or '?' or '*'
                ? '-'
                : character)
                .ToArray());

        return DefaultTaskName + " (" + cleaned + ")";
    }

    /// <summary>
    /// Creates a registration for the program that is running now, under the account that is
    /// running it.
    /// </summary>
    public static WindowsAutoStartRegistration ForCurrentProcess(string? taskName = null)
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
            // rather than an error worth surfacing. A refusal for another reason looks the
            // same from here; that is acceptable because this program always reads the task
            // elevated, and because the reading is only used to decide what the toggle says,
            // never to decide that something was removed.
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
                // Not swallowing this: a refusal here means the task may still be there, and
                // reporting success would leave the toggle saying off while the program went
                // on starting at sign-in. Reading the state afterwards and trusting it would
                // not help either, because a missing task and a refused query fail the same
                // way. The caller is told, and it re-reads the state on its own.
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

    /// <summary>
    /// Whether the task that exists starts this program, as this account, with the privileges
    /// the setting promises.
    /// </summary>
    /// <remarks>
    /// Comparing only the command would call a task registered for another account, without
    /// elevation, or disabled a match, and the Settings page would report an auto-start that
    /// never happens. Each value is read from the section that says what it means: a task
    /// definition carries <c>UserId</c> under both the trigger and the principal, and Task
    /// Scheduler rewrites the trigger's copy as a security identifier, so the first one in
    /// the document is not the account the task runs as.
    /// </remarks>
    private bool PointsAtThisProgram(string taskXml)
    {
        try
        {
            var document = XDocument.Parse(taskXml);

            return Matches(Value(document, "Exec", "Command"), _executablePath, trimQuotes: true)
                && Matches(Value(document, "Principal", "RunLevel"), "HighestAvailable", trimQuotes: false)
                && Matches(Value(document, "Principal", "UserId"), _userId, trimQuotes: false)
                && Matches(Value(document, "Settings", "Enabled"), "true", trimQuotes: false);
        }
        catch (System.Xml.XmlException)
        {
            // The task exists but its definition could not be read, so it cannot be
            // confirmed to start this program.
            return false;
        }
    }

    /// <summary>Reads one element inside a named section of a task definition.</summary>
    private static string? Value(XDocument document, string section, string element) =>
        document
            .Descendants()
            .Where(candidate => candidate.Name.LocalName == section)
            .SelectMany(candidate => candidate.Elements())
            .FirstOrDefault(candidate => candidate.Name.LocalName == element)
            ?.Value;

    /// <summary>Compares one element of a task definition with what this program writes.</summary>
    private static bool Matches(string? value, string expected, bool trimQuotes)
    {
        if (string.IsNullOrWhiteSpace(value))
        {
            return false;
        }

        var actual = trimQuotes ? value.Trim('"').Trim() : value.Trim();
        var wanted = trimQuotes ? expected.Trim('"').Trim() : expected.Trim();

        return string.Equals(actual, wanted, StringComparison.OrdinalIgnoreCase);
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
