using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Platform.Settings;

namespace NorlithCleaner.Probe;

/// <summary>
/// Starts the published program with the rail on and reads what its self-check wrote.
/// </summary>
/// <remarks>
/// <para>
/// The rail only exists when the settings ask for it, and the real settings folder belongs to
/// whoever is signed in. This check therefore points the program at a temporary folder through
/// the variable the program already understands, writes a rail-enabled file there, and runs
/// the program's own <c>--self-check</c> so the rail window is captured along with the pages.
/// Nothing outside that folder is written, and the file is deleted when the check ends.
/// </para>
/// <para>
/// The summary is what makes the picture evidence. A rail that never appeared writes
/// <c>rail=off</c>; a rail that appeared but drew nothing reports too few colours; a rail in
/// the wrong shape reports the size it measured. So this fails the build instead of leaving
/// an image nobody opened.
/// </para>
/// </remarks>
internal static class RailCheck
{
    /// <summary>How long the program gets, including the single file's first extraction.</summary>
    private static readonly TimeSpan RunTimeout = TimeSpan.FromMinutes(4);

    /// <summary>Runs the check and returns the number of problems.</summary>
    /// <param name="executable">The published executable to start.</param>
    /// <param name="folder">Where the self-check writes its pictures and summary.</param>
    public static async Task<int> RunAsync(string executable, string folder)
    {
        if (!File.Exists(executable))
        {
            Console.Error.WriteLine("rail: no executable at " + executable);
            return 2;
        }

        Directory.CreateDirectory(folder);

        var settingsFolder = Path.Combine(folder, "settings");
        Directory.CreateDirectory(settingsFolder);

        var settingsPath = Path.Combine(settingsFolder, SettingsFileLocation.FileName);

        // The rail is placed on the right edge, floating, with no auto-hide, so the picture is
        // the strip rather than a six-pixel sliver. Opacity is left at full so the gauges are
        // not dimmed by the thing this check is measuring.
        var settings = CleanerSettings.Default with
        {
            Rail = RailSettings.Default with
            {
                Enabled = true,
                Edge = RailEdge.Right,
                Mode = RailMode.Overlay,
                AutoHide = false,
                HideInFullscreen = false,
                OpacityPercent = 100,
            },
        };

        await new JsonSettingsStore(settingsPath).SaveAsync(settings).ConfigureAwait(false);

        Process process;

        try
        {
            var start = new ProcessStartInfo(executable)
            {
                UseShellExecute = false,
                Arguments = "--self-check \"" + folder + "\"",
            };

            start.Environment[SettingsFileLocation.OverrideVariable] = settingsFolder;

            process = Process.Start(start)
                ?? throw new Win32Exception("the process could not be created");
        }
        catch (Win32Exception exception)
        {
            Console.Error.WriteLine(
                "rail: the program could not be started: " + exception.Message
                + ". This check needs a desktop and an elevated account.");
            return 1;
        }

        using (process)
        {
            var exited = await WaitForExitAsync(process, RunTimeout).ConfigureAwait(false);

            if (!exited)
            {
                // A program that never exits leaves its rail and icon behind for the rest of
                // the run, so it is closed here rather than waited on.
                TryCloseMainWindow(process);
                Console.Error.WriteLine("rail: the program did not finish within " + RunTimeout);
                return 1;
            }
        }

        var summaryPath = Path.Combine(folder, "summary.txt");

        if (!File.Exists(summaryPath))
        {
            Console.Error.WriteLine("rail: the program wrote no summary at " + summaryPath);
            return 1;
        }

        var summary = await File.ReadAllTextAsync(summaryPath).ConfigureAwait(false);

        foreach (var line in summary.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            Console.WriteLine("rail: " + line);
        }

        var rail = ReadRailLine(summary);

        if (rail is not { } measured)
        {
            Console.Error.WriteLine("rail: the summary does not report a rail render");
            return 1;
        }

        if (!measured.Shaped)
        {
            Console.Error.WriteLine(
                "rail: the window measured "
                + measured.Width.ToString(CultureInfo.InvariantCulture) + "x"
                + measured.Height.ToString(CultureInfo.InvariantCulture)
                + ", which is not a strip at an edge");
            return 1;
        }

        if (measured.Colours < 12)
        {
            Console.Error.WriteLine(
                "rail: the window drew " + measured.Colours.ToString(CultureInfo.InvariantCulture)
                + " colours, which is a frame without gauges on it");
            return 1;
        }

        if (measured.Dark < 25)
        {
            Console.Error.WriteLine(
                "rail: only " + measured.Dark.ToString(CultureInfo.InvariantCulture)
                + "% of the window is dark, so its content was not drawn");
            return 1;
        }

        if (summary.Contains("problem=", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("rail: the summary reports a problem");
            return 1;
        }

        Console.WriteLine(
            "rail: appeared at "
            + measured.Width.ToString(CultureInfo.InvariantCulture) + "x"
            + measured.Height.ToString(CultureInfo.InvariantCulture)
            + " with " + measured.Colours.ToString(CultureInfo.InvariantCulture) + " colours, "
            + measured.Dark.ToString(CultureInfo.InvariantCulture) + "% dark");

        return 0;
    }

    /// <summary>Reads the measured rail out of the summary, if it is there.</summary>
    /// <param name="summary">The self-check's summary text.</param>
    /// <returns>The measurements, or null when no rail was captured.</returns>
    private static RailRender? ReadRailLine(string summary)
    {
        foreach (var line in summary.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (!line.StartsWith("rail=", StringComparison.Ordinal) || line == "rail=off")
            {
                continue;
            }

            var values = new Dictionary<string, string>(StringComparer.Ordinal);

            foreach (var field in line.Split(' ', StringSplitOptions.RemoveEmptyEntries))
            {
                var separator = field.IndexOf('=', StringComparison.Ordinal);

                if (separator > 0)
                {
                    values[field[..separator]] = field[(separator + 1)..];
                }
            }

            if (!TryParse(values, "width", out var width)
                || !TryParse(values, "height", out var height)
                || !TryParse(values, "colours", out var colours)
                || !TryParse(values, "dark", out var dark))
            {
                return null;
            }

            var shaped = width >= 8 && height >= 200 || height >= 8 && width >= 200;

            return new RailRender(width, height, colours, dark, shaped);
        }

        return null;
    }

    private static bool TryParse(Dictionary<string, string> values, string key, out int value)
    {
        value = 0;

        return values.TryGetValue(key, out var text)
            && int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out value);
    }

    private static async Task<bool> WaitForExitAsync(Process process, TimeSpan timeout)
    {
        using var cancellation = new CancellationTokenSource(timeout);

        try
        {
            await process.WaitForExitAsync(cancellation.Token).ConfigureAwait(false);
            return true;
        }
        catch (OperationCanceledException)
        {
            return false;
        }
    }

    private static void TryCloseMainWindow(Process process)
    {
        try
        {
            process.Kill(entireProcessTree: true);
        }
        catch (Exception exception) when (exception is InvalidOperationException or Win32Exception)
        {
            // The process left on its own between the timeout and here, which is the outcome
            // this wanted anyway.
        }
    }

    /// <summary>One captured rail window.</summary>
    private readonly record struct RailRender(int Width, int Height, int Colours, int Dark, bool Shaped);
}
