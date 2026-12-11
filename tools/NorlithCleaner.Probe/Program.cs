using System.Globalization;
using NorlithCleaner.Core.Startup;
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
            Console.Error.WriteLine("usage: NorlithCleaner.Probe <auto-start|soak> [seconds]");
            return 2;
        }

        return args[0] switch
        {
            "auto-start" => await CheckAutoStartAsync().ConfigureAwait(false),
            "soak" => await SoakCheck.RunAsync(Seconds(args)).ConfigureAwait(false),
            _ => Unknown(args[0]),
        };
    }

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
