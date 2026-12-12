using System.Diagnostics;

namespace NorlithCleaner.Probe;

/// <summary>
/// Runs the program's own input-model spike and reports its verdict.
/// </summary>
/// <remarks>
/// The spike lives in the program because only the program can create the window it is
/// about. This check starts it, prints every line it decided, and fails the build unless the
/// final line says the model holds. It keeps the spike's exit code out of the verdict: a
/// crash before the first line is the same answer as a failed assertion, and both have to
/// fail here rather than be read as a missing log.
/// </remarks>
internal static class RailInputCheck
{
    /// <summary>Starts the published program in spike mode and reads its log.</summary>
    /// <param name="executable">The published single-file program.</param>
    /// <param name="logPath">Where the spike writes its verdicts.</param>
    /// <returns>0 when the spike reported a pass, 1 otherwise.</returns>
    public static async Task<int> RunAsync(string executable, string logPath)
    {
        if (!File.Exists(executable))
        {
            Console.Error.WriteLine("rail-input: the published program was not found at " + executable);
            return 2;
        }

        try
        {
            if (File.Exists(logPath))
            {
                File.Delete(logPath);
            }
        }
        catch (IOException exception)
        {
            Console.Error.WriteLine("rail-input: the old log could not be removed: " + exception.Message);
            return 2;
        }

        var startInfo = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
        };

        startInfo.ArgumentList.Add("--rail-input-spike");
        startInfo.ArgumentList.Add(logPath);

        using var process = Process.Start(startInfo)
            ?? throw new InvalidOperationException("The published program could not be started.");

        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(90));

        try
        {
            await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            Console.Error.WriteLine("rail-input: the spike did not finish within ninety seconds");

            try
            {
                process.Kill(entireProcessTree: true);
            }
            catch (InvalidOperationException)
            {
                // It ended between the check and the kill, which is the same outcome here.
            }
        }

        var log = File.Exists(logPath)
            ? await File.ReadAllTextAsync(logPath).ConfigureAwait(false)
            : string.Empty;

        Console.WriteLine("rail-input: what the spike decided");

        foreach (var line in log.Split('\n'))
        {
            Console.WriteLine("  " + line.TrimEnd());
        }

        if (log.Contains("result=pass", StringComparison.Ordinal))
        {
            Console.WriteLine(
                "rail-input: a no-activate window kept hover, took the click and kept its card");
            return 0;
        }

        Console.Error.WriteLine(
            "rail-input: the input model did not hold; every verdict above says which part failed");
        return 1;
    }
}
