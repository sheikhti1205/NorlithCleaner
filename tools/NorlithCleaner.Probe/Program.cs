using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Xml.Linq;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Platform.Memory;
using NorlithCleaner.Platform.Startup;

namespace NorlithCleaner.Probe;

/// <summary>
/// Checks the parts of the program that cannot be verified by compiling it.
/// </summary>
/// <remarks>
/// Each check prints what it did and what it found, and the exit code is the verdict. The
/// harness runs on a disposable machine and undoes everything it does.
/// </remarks>
internal static class Program
{
    private static async Task<int> Main(string[] args)
    {
        if (args.Length == 0)
        {
            Console.Error.WriteLine(
                "usage: NorlithCleaner.Probe <auto-start|operations|soak|ui|page-write|rail-input|rail> [seconds or paths]");
            return 2;
        }

        return args[0] switch
        {
            "auto-start" => await CheckAutoStartAsync().ConfigureAwait(false),
            "operations" => CheckOperations(),
            "soak" => await SoakCheck.RunAsync(Seconds(args)).ConfigureAwait(false),
            "ui" => args.Length >= 3
                ? await DesktopCheck.RunAsync(args[1], args[2]).ConfigureAwait(false)
                : Missing("ui <published executable> <folder for the page images>"),
            "page-write" => args.Length >= 3
                ? await PageWriteCheck.RunAsync(args[1], args[2]).ConfigureAwait(false)
                : Missing("page-write <published executable> <folder for the page images>"),
            "rail-input" => args.Length >= 3
                ? await RailInputCheck.RunAsync(args[1], args[2]).ConfigureAwait(false)
                : Missing("rail-input <published executable> <log file>"),
            "rail" => args.Length >= 3
                ? await RailCheck.RunAsync(args[1], args[2]).ConfigureAwait(false)
                : Missing("rail <published executable> <folder for the rail image>"),
            _ => Unknown(args[0]),
        };
    }

    private static int Missing(string usage)
    {
        Console.Error.WriteLine("usage: NorlithCleaner.Probe " + usage);
        return 2;
    }

    /// <summary>
    /// Runs every native operation once and reports what each one returned.
    /// </summary>
    /// <remarks>
    /// This is the only place the ported calls are actually made during a build. It proves
    /// that the signatures, the structure sizes and the privilege names are right, because a
    /// wrong one comes back as a failure with a status instead of an answer. It does not
    /// prove the operations help on a real desktop, and it does not fail on a refusal the
    /// machine explains: a drive that will not flush is a report this program handles, not a
    /// defect in it. A status that means the call itself was wrong does fail the build.
    /// </remarks>
    private static int CheckOperations()
    {
        var executor = new WindowsMemoryOperationExecutor();
        var problems = 0;

        foreach (var info in MemoryOperationCatalog.All)
        {
            OperationOutcome outcome;

            try
            {
                outcome = executor.Execute(info.Operation);
            }
            catch (Exception exception) when (exception is not OutOfMemoryException)
            {
                // An exception here is a defect in this program, not an answer from Windows:
                // the executor is written to turn every native refusal into a result.
                Console.Error.WriteLine(
                    info.DisplayName + ": threw " + exception.GetType().Name + ": " + exception.Message);
                problems++;
                continue;
            }

            if (outcome.Operation != info.Operation)
            {
                Console.Error.WriteLine(
                    info.DisplayName + ": the result names " + outcome.Operation + " instead.");
                problems++;
                continue;
            }

            Console.WriteLine(
                info.DisplayName + ": "
                + (outcome.Succeeded
                    ? "completed"
                    : "reported failure: " + outcome.FailureMessage));

            // Some refusals are the machine's: a drive that will not flush, a cache with
            // nothing to shrink. The statuses below are not. A buffer the wrong size, a
            // parameter the call rejects, and a privilege the process does not hold or cannot
            // name all mean this program asked wrongly, which no amount of machine state
            // explains. The two privilege codes arrive as Win32 errors, which is why they sit
            // in the same list as the NT statuses.
            if (!outcome.Succeeded && IsCallDefect(outcome.NativeErrorCode))
            {
                Console.Error.WriteLine(
                    info.DisplayName + ": this is a defect in the call, not a refusal by the machine.");
                problems++;
            }
        }

        if (problems > 0)
        {
            Console.Error.WriteLine("operations: " + problems + " did not return a usable result");
            return 1;
        }

        Console.WriteLine("operations: every operation returned a result");
        return 0;
    }

    /// <summary>Whether a status means the request itself was wrong.</summary>
    /// <remarks>
    /// <c>ERROR_NOT_ALL_ASSIGNED</c> and <c>ERROR_NO_SUCH_PRIVILEGE</c> are the two ways a
    /// misspelt or unavailable privilege name reaches this program, and both would otherwise
    /// read as a failure the machine is responsible for.
    /// </remarks>
    private static bool IsCallDefect(int status) => status is
        unchecked((int)0xC000000D) // STATUS_INVALID_PARAMETER
        or unchecked((int)0xC0000023) // STATUS_BUFFER_TOO_SMALL
        or unchecked((int)0xC0000061) // STATUS_PRIVILEGE_NOT_HELD
        or 1300 // ERROR_NOT_ALL_ASSIGNED
        or 1313; // ERROR_NO_SUCH_PRIVILEGE

    private static int Seconds(string[] args)
    {
        if (args.Length < 2)
        {
            return 30;
        }

        return int.TryParse(args[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out var seconds)
            && seconds > 0
            && seconds <= 3600
                ? seconds
                : 30;
    }

    private static int Unknown(string check)
    {
        Console.Error.WriteLine("unknown check: " + check);
        return 2;
    }

    /// <summary>
    /// Creates a task, reads it back, removes it, and confirms it is gone.
    /// </summary>
    /// <remarks>
    /// Two names are used. One carries a random suffix, so a check running beside another one
    /// cannot see or delete the other's task. The other is the name the program itself builds
    /// for the signed-in account, which is what a real registration uses: it proves that the
    /// per-account name Task Scheduler is given is one it accepts.
    /// </remarks>
    private static async Task<int> CheckAutoStartAsync()
    {
        var unique = "Norlith Cleaner probe "
            + Guid.NewGuid().ToString("N", CultureInfo.InvariantCulture)[..8];

        var problems = await CycleAsync(WindowsAutoStartRegistration.ForCurrentProcess(unique)).ConfigureAwait(false)
            + await CycleAsync(WindowsAutoStartRegistration.ForCurrentProcess()).ConfigureAwait(false);

        if (problems == 0)
        {
            Console.WriteLine("auto-start registration: ok");
        }

        return problems == 0 ? 0 : 1;
    }

    /// <summary>Runs one create, read and remove cycle, and returns the number of problems.</summary>
    private static async Task<int> CycleAsync(WindowsAutoStartRegistration registration)
    {
        var label = "[" + registration.TaskName + "] ";

        try
        {
            var initial = await registration.GetStateAsync().ConfigureAwait(false);

            if (initial != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine(label + "expected NotRegistered before the task exists, got " + initial);
                return 1;
            }

            await registration.SetEnabledAsync(true).ConfigureAwait(false);

            var afterCreate = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after create:  " + afterCreate);

            if (afterCreate != AutoStartState.Registered)
            {
                Console.Error.WriteLine(label + "expected Registered after creating the task, got " + afterCreate);
                await DumpTaskAsync(registration.TaskName).ConfigureAwait(false);
                return 1;
            }

            // Disabling a task leaves it present but stops it running, which is the state a
            // user reaches by turning the entry off in Task Scheduler rather than in this
            // program. The reading has to see the difference, otherwise the Settings page
            // offers to turn on an auto-start that never happens.
            //
            // The task is re-registered from its own definition with the flag changed, rather
            // than through `schtasks /Change`: that subcommand refuses this task on the runner
            // with an exit code and no message, and what this check needs is a disabled task,
            // not a particular way of producing one.
            var disabled = await SetTaskEnabledAsync(registration.TaskName, enabled: false).ConfigureAwait(false);
            var afterDisable = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after disable: " + afterDisable);

            if (disabled != 0)
            {
                Console.Error.WriteLine(label + "the task could not be disabled, so the check is incomplete");
                return 1;
            }

            if (afterDisable != AutoStartState.RegisteredElsewhere)
            {
                Console.Error.WriteLine(
                    label + "expected RegisteredElsewhere for a disabled task, got " + afterDisable);
                return 1;
            }

            var reEnabled = await SetTaskEnabledAsync(registration.TaskName, enabled: true).ConfigureAwait(false);
            var afterEnable = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after enable:  " + afterEnable);

            if (reEnabled != 0)
            {
                Console.Error.WriteLine(label + "the task could not be enabled again, so the check is incomplete");
                return 1;
            }

            if (afterEnable != AutoStartState.Registered)
            {
                Console.Error.WriteLine(
                    label + "expected Registered after enabling the task again, got " + afterEnable);
                await DumpTaskAsync(registration.TaskName).ConfigureAwait(false);
                return 1;
            }

            // A trigger can be disabled on its own, leaving the task enabled: that is what
            // Task Scheduler's Disable on the sign-in trigger produces, and it is a different
            // element from the task's own flag. The trigger will not fire, so the reading must
            // not call it registered.
            var triggerOff = await SetTriggerEnabledAsync(registration.TaskName, enabled: false).ConfigureAwait(false);
            var afterTriggerOff = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after trigger off: " + afterTriggerOff);

            if (triggerOff != 0)
            {
                Console.Error.WriteLine(label + "the trigger could not be disabled, so the check is incomplete");
                return 1;
            }

            if (afterTriggerOff != AutoStartState.RegisteredElsewhere)
            {
                Console.Error.WriteLine(
                    label + "expected RegisteredElsewhere for a disabled trigger, got " + afterTriggerOff);
                await DumpTaskAsync(registration.TaskName).ConfigureAwait(false);
                return 1;
            }

            var triggerOn = await SetTriggerEnabledAsync(registration.TaskName, enabled: true).ConfigureAwait(false);
            var afterTriggerOn = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after trigger on:  " + afterTriggerOn);

            if (triggerOn != 0 || afterTriggerOn != AutoStartState.Registered)
            {
                Console.Error.WriteLine(
                    label + "expected Registered after enabling the trigger again, got " + afterTriggerOn);
                await DumpTaskAsync(registration.TaskName).ConfigureAwait(false);
                return 1;
            }

            await registration.SetEnabledAsync(false).ConfigureAwait(false);

            var afterDelete = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine(label + "after delete:  " + afterDelete);

            if (afterDelete != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine(label + "expected NotRegistered after deleting the task, got " + afterDelete);
                return 1;
            }

            return 0;
        }
        finally
        {
            // A failed check must not leave the task behind on the machine.
            try
            {
                if ((await registration.GetStateAsync().ConfigureAwait(false)) != AutoStartState.NotRegistered)
                {
                    await registration.SetEnabledAsync(false).ConfigureAwait(false);
                }
            }
            catch (AutoStartRegistrationException exception)
            {
                Console.Error.WriteLine(label + "cleanup failed: " + exception.Message);
            }
        }
    }

    /// <summary>Re-registers an existing task with the task's own enabled flag changed.</summary>
    private static Task<int> SetTaskEnabledAsync(string taskName, bool enabled) =>
        RewriteTaskAsync(taskName, (document, ns) => SetFlag(document, ns, ["Settings"], "Enabled", enabled));

    /// <summary>Re-registers an existing task with its sign-in trigger enabled or disabled.</summary>
    private static Task<int> SetTriggerEnabledAsync(string taskName, bool enabled) =>
        RewriteTaskAsync(
            taskName,
            (document, ns) => SetFlag(document, ns, ["Triggers", "LogonTrigger"], "Enabled", enabled));

    /// <summary>
    /// Re-registers an existing task after changing one element of its definition.
    /// </summary>
    /// <remarks>
    /// The task's own definition is read back, the element is set in it, and the result is
    /// registered over the task. Task Scheduler drops settings that equal their default, so a
    /// working task comes back without the element; setting a flag means adding it, not
    /// editing one that is already there.
    /// </remarks>
    /// <returns>The exit code of the registration, or of the read that came before it.</returns>
    private static async Task<int> RewriteTaskAsync(string taskName, Func<XDocument, XNamespace, bool> change)
    {
        var (queryExit, xml, queryError) = await RunSchtasksAsync("/Query", "/TN", taskName, "/XML").ConfigureAwait(false);

        if (queryExit != 0)
        {
            Console.Error.WriteLine("the task could not be read back: " + queryExit.ToString(CultureInfo.InvariantCulture));
            Console.Error.WriteLine(queryError);
            return queryExit;
        }

        var document = XDocument.Parse(xml);
        var ns = document.Root?.Name.Namespace ?? XNamespace.None;

        if (document.Root is null || !change(document, ns))
        {
            Console.Error.WriteLine("the task definition has no element to change");
            return 1;
        }

        var path = Path.Combine(
            Path.GetTempPath(),
            "norlith-probe-" + Guid.NewGuid().ToString("N", CultureInfo.InvariantCulture) + ".xml");

        try
        {
            // Task Scheduler reads the definition as UTF-16 and rejects a document whose
            // declaration and bytes disagree.
            await File.WriteAllTextAsync(path, document.ToString(), new UnicodeEncoding(false, true))
                .ConfigureAwait(false);

            var (exitCode, output, error) = await RunSchtasksAsync(
                "/Create", "/TN", taskName, "/XML", path, "/F").ConfigureAwait(false);

            if (exitCode != 0)
            {
                Console.Error.WriteLine("the task could not be registered again: " + exitCode.ToString(CultureInfo.InvariantCulture));
                Console.Error.WriteLine("  out: " + output);
                Console.Error.WriteLine("  err: " + error);
            }

            return exitCode;
        }
        finally
        {
            if (File.Exists(path))
            {
                File.Delete(path);
            }
        }
    }

    /// <summary>Sets a flag inside a section, adding it when Task Scheduler dropped it.</summary>
    /// <param name="document">The task definition.</param>
    /// <param name="ns">The definition's namespace.</param>
    /// <param name="path">The section to change, outermost element first.</param>
    /// <param name="flag">The element to set inside that section.</param>
    /// <param name="enabled">The value to write.</param>
    /// <returns>False when the document has no such section.</returns>
    private static bool SetFlag(
        XDocument document,
        XNamespace ns,
        string[] path,
        string flag,
        bool enabled)
    {
        var parent = document.Root;

        foreach (var name in path)
        {
            parent = parent?.Element(ns + name);

            if (parent is null)
            {
                return false;
            }
        }

        if (parent is null)
        {
            return false;
        }

        var element = parent.Element(ns + flag);

        if (element is null)
        {
            // Task Scheduler leaves out an element that holds the default, so a flag it never
            // wrote has to be added rather than set. The probe reads the task back after every
            // rewrite and stops when schtasks refuses the definition, so a position Task
            // Scheduler will not accept fails the check instead of passing quietly.
            parent.AddFirst(new XElement(ns + flag, enabled ? "true" : "false"));
        }
        else
        {
            element.Value = enabled ? "true" : "false";
        }

        return true;
    }

    /// <summary>
    /// Prints the definition Task Scheduler returned, so a mismatch can be read rather than
    /// guessed at.
    /// </summary>
    private static async Task DumpTaskAsync(string taskName)
    {
        var (_, output, error) = await RunSchtasksAsync("/Query", "/TN", taskName, "/XML").ConfigureAwait(false);

        Console.Error.WriteLine("the definition Task Scheduler returned:");

        foreach (var line in (output + error).Split('\n'))
        {
            Console.Error.WriteLine("  " + line.TrimEnd());
        }
    }

    /// <summary>Runs <c>schtasks.exe</c> and returns what it said.</summary>
    private static async Task<(int ExitCode, string Output, string Error)> RunSchtasksAsync(params string[] arguments)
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
            ?? throw new InvalidOperationException("schtasks.exe could not be started.");

        var output = process.StandardOutput.ReadToEndAsync();
        var error = process.StandardError.ReadToEndAsync();

        await process.WaitForExitAsync().ConfigureAwait(false);

        return (process.ExitCode, await output.ConfigureAwait(false), await error.ConfigureAwait(false));
    }
}
