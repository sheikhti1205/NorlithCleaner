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
    private string? _accountSid;
    private bool _sidRead;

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
            // A missing task and a refused query both come back as a non-zero exit code, and
            // the message is localised, so the exit code cannot tell them apart. Task
            // Scheduler keeps each registration on disk, and that is the fact that separates
            // "nothing is registered" from "something is registered and could not be read".
            // Only the first may be reported as no task: reporting the second as no task
            // would let the Settings page and the import skip a change that is still needed
            // and say they succeeded.
            if (TaskRegistrationExists())
            {
                throw new AutoStartRegistrationException(
                    "The sign-in task could not be read. " + Describe(result));
            }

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
                // on starting at sign-in. The caller reads the state again and stores what it
                // reports, so a delete that failed after removing the task still ends with the
                // file saying what is true.
                throw new AutoStartRegistrationException(
                    "The sign-in task could not be removed. " + Describe(deleted));
            }

            return;
        }

        var definition = Path.Combine(Path.GetTempPath(), "norlith-task-" + Guid.NewGuid().ToString("N") + ".xml");

        try
        {
            try
            {
                await using (var stream = File.Create(definition))
                {
                    ScheduledTaskDefinition.Write(stream, _executablePath, _userId);
                }
            }
            catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
            {
                // A definition that cannot be written is the same answer as a command that
                // refuses the task, and the caller is promised one exception type.
                throw new AutoStartRegistrationException(
                    "The sign-in task's definition could not be written to a temporary file. "
                        + exception.Message,
                    exception);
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
            DeleteDefinitionFile(definition);
        }
    }

    /// <summary>Removes the temporary task definition, leaving a louder failure alone.</summary>
    /// <remarks>
    /// The definition holds nothing secret and the next attempt writes a new one, so a failed
    /// delete is not worth replacing the answer the caller is about to receive; it is only
    /// traced.
    /// </remarks>
    private static void DeleteDefinitionFile(string path)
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
            Debug.WriteLine("The temporary task definition could not be deleted: " + exception.Message);
        }
    }

    /// <summary>
    /// Whether the task that exists starts this program, as this account, with the privileges
    /// the setting promises.
    /// </summary>
    /// <remarks>
    /// Comparing only the command would call a task registered for another account, without
    /// elevation, or disabled a match, and the Settings page would report an auto-start that
    /// never happens. Every comparison is against what the task would actually do rather than
    /// against the bytes this program wrote, because Task Scheduler normalises a definition
    /// on the way in: it stores one account as a security identifier and drops settings that
    /// equal their default, so a byte comparison would fail on a task that is exactly right.
    /// The task itself can be disabled, and its sign-in trigger can be disabled on its own
    /// while the task stays enabled; either one stops it firing, so both are read.
    /// </remarks>
    private bool PointsAtThisProgram(string taskXml)
    {
        try
        {
            var document = XDocument.Parse(taskXml);

            return Matches(Value(document, "Exec", "Command"), _executablePath, trimQuotes: true)
                && Matches(
                    Value(document, "Exec", "Arguments"),
                    ScheduledTaskDefinition.LogonArgument,
                    trimQuotes: true)
                && Matches(Value(document, "Principal", "RunLevel"), "HighestAvailable", trimQuotes: false)
                && NamesThisAccount(Value(document, "Principal", "UserId"))
                && NamesThisAccount(Value(document, "LogonTrigger", "UserId"))
                && Enabled(Value(document, "LogonTrigger", "Enabled"))
                && Enabled(Value(document, "Settings", "Enabled"));
        }
        catch (System.Xml.XmlException)
        {
            // The task exists but its definition could not be read, so it cannot be
            // confirmed to start this program.
            return false;
        }
    }

    /// <summary>Whether Task Scheduler has a file for this task.</summary>
    /// <remarks>
    /// <para>
    /// Task Scheduler stores every registration under <c>System32\Tasks</c>, at a path that
    /// mirrors the task's folder and name, so the file is present exactly when a registration
    /// exists. Reading the folder is possible because the program always runs elevated.
    /// </para>
    /// <para>
    /// <c>File.Exists</c> is not used to decide this: it answers false both for a file that is
    /// missing and for one it was not allowed to look at, which would report an entry nobody
    /// can see as no entry. Asking for the attributes separates the two, and a file that cannot
    /// be inspected is reported as an unreadable state instead of as a missing one.
    /// </para>
    /// </remarks>
    private bool TaskRegistrationExists()
    {
        string path;

        try
        {
            path = Path.Combine(Environment.SystemDirectory, "Tasks", _taskName);
        }
        catch (Exception exception) when (exception is ArgumentException or NotSupportedException)
        {
            throw new AutoStartRegistrationException(
                "The sign-in task's location could not be formed. " + exception.Message,
                exception);
        }

        try
        {
            _ = File.GetAttributes(path);
            return true;
        }
        catch (Exception exception) when (exception is FileNotFoundException or DirectoryNotFoundException)
        {
            return false;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            throw new AutoStartRegistrationException(
                "The sign-in task's state could not be checked. " + exception.Message,
                exception);
        }
    }

    /// <summary>Whether a task element names the account the setting is for.</summary>
    /// <remarks>
    /// Task Scheduler does not give back the definition it was handed. The principal's account
    /// is stored as a security identifier and the logon trigger's as the account name, so the
    /// same account arrives in two forms in one document, and a comparison against either form
    /// alone calls a correct task wrong.
    /// </remarks>
    private bool NamesThisAccount(string? value)
    {
        if (string.IsNullOrWhiteSpace(value))
        {
            return false;
        }

        var text = value.Trim();

        if (text.StartsWith("S-1-", StringComparison.OrdinalIgnoreCase))
        {
            return string.Equals(text, AccountSid(), StringComparison.OrdinalIgnoreCase);
        }

        // The account name alone is not accepted: a task registered for another machine's or
        // domain's account of the same short name would match, and this program would report
        // an auto-start that never runs at this account's sign-in.
        return string.Equals(text, _userId, StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>The account's security identifier, or null when it cannot be resolved.</summary>
    /// <remarks>
    /// Resolving can fail when the account belongs to a domain that cannot be reached. The
    /// answer is cached either way: the process's account does not change while it runs, and a
    /// lookup that failed once would fail the same way on every later read.
    /// </remarks>
    private string? AccountSid()
    {
        if (_sidRead)
        {
            return _accountSid;
        }

        _sidRead = true;

        try
        {
            _accountSid = new NTAccount(_userId).Translate(typeof(SecurityIdentifier)) is SecurityIdentifier sid
                ? sid.Value
                : null;
        }
        catch (SystemException)
        {
            // IdentityNotMappedException, which derives from it, is the ordinary failure here.
            _accountSid = null;
        }

        return _accountSid;
    }

    /// <summary>Whether the task is enabled, treating an absent element as enabled.</summary>
    /// <remarks>
    /// Task Scheduler drops every setting that equals its default, and <c>Enabled</c> defaults
    /// to true. A working task therefore comes back with no <c>Enabled</c> element at all, and
    /// only a disabled one carries <c>false</c>. Reading absence as "not enabled" would report
    /// every correct registration as a broken one.
    /// </remarks>
    private static bool Enabled(string? value) =>
        string.IsNullOrWhiteSpace(value)
        || string.Equals(value.Trim(), "true", StringComparison.OrdinalIgnoreCase);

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

        try
        {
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
        catch (Exception exception) when (exception is System.ComponentModel.Win32Exception or IOException or InvalidOperationException)
        {
            // `Process.Start` reports a program that policy or security software would not let
            // this process run as a `Win32Exception`, and the output pipes can fail if the
            // program ends in an unusual way. The interface promises one exception type for
            // every refusal, so a caller never has to know which layer said no.
            throw new AutoStartRegistrationException(
                "The Task Scheduler command could not be run. " + exception.Message,
                exception);
        }
    }

    private sealed record ProcessResult(int ExitCode, string StandardOutput, string StandardError)
    {
        public bool Succeeded => ExitCode == 0;
    }
}
