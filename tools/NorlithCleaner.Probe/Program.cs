using System.Diagnostics;
using System.Globalization;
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
            Console.Error.WriteLine("usage: NorlithCleaner.Probe <auto-start|operations|soak|ui> [seconds or paths]");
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

    /// <summary>
    /// Prints the definition Task Scheduler returned, so a mismatch can be read rather than
    /// guessed at.
    /// </summary>
    private static async Task DumpTaskAsync(string taskName)
    {
        var startInfo = new ProcessStartInfo("schtasks.exe")
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };

        startInfo.ArgumentList.Add("/Query");
        startInfo.ArgumentList.Add("/TN");
        startInfo.ArgumentList.Add(taskName);
        startInfo.ArgumentList.Add("/XML");

        using var process = Process.Start(startInfo);

        if (process is null)
        {
            return;
        }

        var output = process.StandardOutput.ReadToEndAsync();
        var error = process.StandardError.ReadToEndAsync();

        await process.WaitForExitAsync().ConfigureAwait(false);

        Console.Error.WriteLine("the definition Task Scheduler returned:");

        foreach (var line in (await output.ConfigureAwait(false) + await error.ConfigureAwait(false)).Split('\n'))
        {
            Console.Error.WriteLine("  " + line.TrimEnd());
        }
    }
}
