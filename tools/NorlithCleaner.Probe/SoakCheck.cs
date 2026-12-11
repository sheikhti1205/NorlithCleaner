using System.Diagnostics;
using System.Globalization;
using NorlithCleaner.Core.Diagnostics;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Platform.Memory;

namespace NorlithCleaner.Probe;

/// <summary>
/// Runs the program's own parts in a loop and watches what the process does while it runs.
/// </summary>
/// <remarks>
/// <para>
/// This is not a test of the memory operations, and it deliberately runs none of them. What
/// it exercises is the plumbing a long session keeps using: reading the machine, running the
/// coordinator to completion, building a report, and writing and reading the settings file.
/// A leak or a growing thread count in that path is what makes an app that was fine for ten
/// minutes unusable after a day.
/// </para>
/// <para>
/// The bounds are generous on purpose. The runtime creates and retires pool threads on its
/// own, so the check is for growth that keeps going, not for any change at all.
/// </para>
/// </remarks>
internal static class SoakCheck
{
    private const int MaximumThreadGrowth = 8;
    private const int MaximumHandleGrowth = 64;

    // What is held, not what the allocator has committed. The committed figure follows the
    // allocation rate rather than the retention rate, so a faster machine produces a bigger
    // number without retaining anything: it is reported and not asserted.
    private const long MaximumLiveGrowthBytes = 16L * 1024 * 1024;

    internal static async Task<int> RunAsync(int seconds)
    {
        var directory = Path.Combine(
            Path.GetTempPath(),
            "norlith-soak-" + Guid.NewGuid().ToString("N", CultureInfo.InvariantCulture));

        Directory.CreateDirectory(directory);

        try
        {
            var store = new JsonSettingsStore(Path.Combine(directory, "settings.json"));
            var provider = new WindowsMemorySnapshotProvider();

            using var coordinator = new CleanupCoordinator(
                provider,
                new NoOperationExecutor(),
                TimeProvider.System);

            // The first pass warms everything up: the thread pool, the JSON serializer and
            // the settings file. Measuring before that would count warm-up as growth.
            await IterateAsync(coordinator, provider, store, 1).ConfigureAwait(false);

            var before = Take(forceCollection: true);
            var deadline = DateTime.UtcNow.AddSeconds(seconds);
            var iterations = 0;

            while (DateTime.UtcNow < deadline)
            {
                await IterateAsync(coordinator, provider, store, 3).ConfigureAwait(false);
                iterations += 3;
            }

            var after = Take(forceCollection: true);

            Console.WriteLine(
                "iterations: " + iterations.ToString(CultureInfo.InvariantCulture)
                + " over " + seconds.ToString(CultureInfo.InvariantCulture) + " s");
            Console.WriteLine("threads:   " + before.Threads + " -> " + after.Threads);
            Console.WriteLine("handles:   " + before.Handles + " -> " + after.Handles);
            Console.WriteLine(
                "live:      "
                + Mb(before.LiveBytes) + " MB -> " + Mb(after.LiveBytes) + " MB");
            Console.WriteLine(
                "private:   "
                + Mb(before.PrivateBytes) + " MB -> " + Mb(after.PrivateBytes) + " MB (reported, not asserted)");

            var failures = 0;

            failures += Check("threads", after.Threads, before.Threads, MaximumThreadGrowth);
            failures += Check("handles", after.Handles, before.Handles, MaximumHandleGrowth);
            failures += Check("live bytes", after.LiveBytes, before.LiveBytes, MaximumLiveGrowthBytes);

            if (failures > 0)
            {
                Console.Error.WriteLine("soak: growth did not settle");
                return 1;
            }

            Console.WriteLine("soak: ok");
            return 0;
        }
        finally
        {
            try
            {
                Directory.Delete(directory, recursive: true);
            }
            catch (IOException)
            {
                // A temporary folder that could not be removed must not fail the check.
            }
        }
    }

    private static async Task IterateAsync(
        CleanupCoordinator coordinator,
        WindowsMemorySnapshotProvider provider,
        JsonSettingsStore store,
        int count)
    {
        for (var index = 0; index < count; index++)
        {
            var snapshot = await provider.GetSnapshotAsync().ConfigureAwait(false);

            if (snapshot.TotalPhysicalBytes == 0 || snapshot.AvailablePhysicalBytes > snapshot.TotalPhysicalBytes)
            {
                throw new InvalidOperationException("The memory reading was not usable.");
            }

            var report = await coordinator.RunAsync(MemoryOperationCatalog.DefaultSelection).ConfigureAwait(false);

            if (report.Outcomes.Count != MemoryOperationCatalog.DefaultSelection.Count)
            {
                throw new InvalidOperationException("The report did not cover the selection.");
            }

            var settings = CleanerSettings.Default with { CloseToTray = index % 2 == 0 };

            await store.SaveAsync(settings).ConfigureAwait(false);

            var loaded = await store.LoadAsync().ConfigureAwait(false);

            if (loaded.Warning is not null)
            {
                throw new InvalidOperationException("The settings did not survive a save and a load.");
            }

            _ = DiagnosticsReport.Build(new DiagnosticsInput
            {
                AppVersion = Platform.Diagnostics.DiagnosticsEnvironment.AppVersion,
                OperatingSystem = Platform.Diagnostics.DiagnosticsEnvironment.OperatingSystem,
                OperatingSystemVersion = Platform.Diagnostics.DiagnosticsEnvironment.OperatingSystemVersion,
                Architecture = Platform.Diagnostics.DiagnosticsEnvironment.Architecture,
                RuntimeVersion = Platform.Diagnostics.DiagnosticsEnvironment.RuntimeVersion,
                Settings = loaded.Settings,
                AutoStartState = "not read by the soak check",
                Memory = snapshot,
                LastRun = report,
                GeneratedAt = DateTimeOffset.Now,
            });
        }
    }

    private static Sample Take(bool forceCollection)
    {
        if (forceCollection)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
        }

        using var process = Process.GetCurrentProcess();

        process.Refresh();

        // The live figure is what the collector still reaches after a full collection, which
        // is what the program is holding on to. The private figure is the whole committed
        // process, most of which is the runtime's own arenas and the native heap; it is
        // reported so a real growth in it is visible, and it is not asserted, because it
        // follows the allocation rate rather than the retention rate.
        //
        // The handle count is read from the properties of the current process object; the
        // refresh above is what makes them current rather than from process start.
        return new Sample(
            process.Threads.Count,
            process.HandleCount,
            GC.GetTotalMemory(forceFullCollection: true),
            process.PrivateMemorySize64);
    }

    private static string Mb(long bytes) =>
        ((double)bytes / 1024d / 1024d).ToString("0.0", CultureInfo.InvariantCulture);

    private static int Check(string name, long after, long before, long allowedGrowth)
    {
        var growth = after - before;

        if (growth <= allowedGrowth)
        {
            return 0;
        }

        Console.Error.WriteLine(
            name + " grew by " + growth.ToString(CultureInfo.InvariantCulture)
            + ", which is more than the " + allowedGrowth.ToString(CultureInfo.InvariantCulture) + " allowed");

        return 1;
    }

    private readonly record struct Sample(int Threads, int Handles, long LiveBytes, long PrivateBytes);

    /// <summary>
    /// An executor that does nothing, so the soak check exercises the program's own code
    /// and not the machine's memory.
    /// </summary>
    private sealed class NoOperationExecutor : IMemoryOperationExecutor
    {
        public OperationOutcome Execute(MemoryOperation operation) => new()
        {
            Operation = operation,
            Succeeded = true,
            Duration = TimeSpan.Zero,
        };
    }
}
