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
            Console.Error.WriteLine("usage: NorlithCleaner.Probe <auto-start|operations|soak> [seconds]");
            return 2;
        }

        return args[0] switch
        {
            "auto-start" => await CheckAutoStartAsync().ConfigureAwait(false),
            "operations" => CheckOperations(),
            "soak" => await SoakCheck.RunAsync(Seconds(args)).ConfigureAwait(false),
            _ => Unknown(args[0]),
        };
    }

    /// <summary>
    /// Runs every native operation once and reports what each one returned.
    /// </summary>
    /// <remarks>
    /// This is the only place the ported calls are actually made during a build. It proves
    /// that the signatures, the structure sizes and the privilege names are right, because a
    /// wrong one comes back as a failure with a status instead of an answer. It does not
    /// prove the operations help on a real desktop, and it deliberately does not fail the
    /// build when the operating system declines one: a status this program can report is a
    /// working program, and which statuses a runner produces is worth seeing rather than
    /// asserting.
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
            // nothing to shrink. The three below are not. A buffer the wrong size, a
            // parameter the call rejects and a privilege it is not holding all mean this
            // program asked wrongly, which no amount of machine state explains.
            if (!outcome.Succeeded
                && (outcome.NativeErrorCode is not 0
                    ? IsCallDefect(outcome.NativeErrorCode)
                    : (outcome.FailureMessage ?? string.Empty).StartsWith(
                        "Windows would not enable",
                        StringComparison.Ordinal)))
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
    private static bool IsCallDefect(int status) => status is
        unchecked((int)0xC000000D) // STATUS_INVALID_PARAMETER
        or unchecked((int)0xC0000023) // STATUS_BUFFER_TOO_SMALL
        or unchecked((int)0xC0000061); // STATUS_PRIVILEGE_NOT_HELD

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
    /// The task name carries a random suffix so a check running beside another one cannot
    /// see or delete the other's task.
    /// </remarks>
    private static async Task<int> CheckAutoStartAsync()
    {
        var taskName = "Norlith Cleaner probe "
            + Guid.NewGuid().ToString("N", CultureInfo.InvariantCulture)[..8];

        var registration = WindowsAutoStartRegistration.ForCurrentProcess(taskName);

        try
        {
            var initial = await registration.GetStateAsync().ConfigureAwait(false);

            if (initial != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine("expected NotRegistered before the task exists, got " + initial);
                return 1;
            }

            Console.WriteLine("before create: " + initial);

            await registration.SetEnabledAsync(true).ConfigureAwait(false);

            var afterCreate = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine("after create:  " + afterCreate);

            if (afterCreate != AutoStartState.Registered)
            {
                Console.Error.WriteLine("expected Registered after creating the task, got " + afterCreate);
                return 1;
            }

            await registration.SetEnabledAsync(false).ConfigureAwait(false);

            var afterDelete = await registration.GetStateAsync().ConfigureAwait(false);
            Console.WriteLine("after delete:  " + afterDelete);

            if (afterDelete != AutoStartState.NotRegistered)
            {
                Console.Error.WriteLine("expected NotRegistered after deleting the task, got " + afterDelete);
                return 1;
            }

            Console.WriteLine("auto-start registration: ok");
            return 0;
        }
        finally
        {
            // A failed check must not leave the task behind on the machine.
            try
            {
                await registration.SetEnabledAsync(false).ConfigureAwait(false);
            }
            catch (AutoStartRegistrationException exception)
            {
                Console.Error.WriteLine("cleanup failed: " + exception.Message);
            }
        }
    }
}
