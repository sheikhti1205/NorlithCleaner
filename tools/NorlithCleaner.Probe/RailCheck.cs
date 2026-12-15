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

    /// <summary>Runs the rail check in both modes and returns the number of problems.</summary>
    /// <param name="executable">The published executable to start.</param>
    /// <param name="folder">Where the self-check writes its pictures and summaries.</param>
    /// <remarks>
    /// The rail is checked twice. The first run floats, which is what the picture and the
    /// colour count are for. The second asks for a reserved strip, because the reservation is
    /// the one part of the rail that talks to the shell: it either holds the edge or falls
    /// back to floating, and both outcomes are worth a run of their own. The floating run's
    /// work area is the figure the docked run is measured against — a strip that claims to be
    /// reserved while the desktop is still its full width was not reserved at all.
    /// </remarks>
    public static async Task<int> RunAsync(string executable, string folder)
    {
        var floating = await CheckAsync(executable, folder, RailMode.Overlay, 0).ConfigureAwait(false);
        var before = ReadWorkAreaWidth(Path.Combine(folder, "summary.txt"));

        var docked = await CheckAsync(
            executable,
            Path.Combine(folder, "dock"),
            RailMode.Dock,
            before).ConfigureAwait(false);

        return floating + docked;
    }

    /// <summary>Names the probe as an excluded program for the floating startup check.</summary>
    /// <param name="mode">The rail mode being run.</param>
    /// <returns>The exclusion list for that run.</returns>
    private static IReadOnlyList<string> ExcludedFor(RailMode mode)
    {
        if (mode != RailMode.Overlay)
        {
            return [];
        }

        return [Process.GetCurrentProcess().ProcessName];
    }

    /// <summary>Runs one mode of the check and returns the number of problems.</summary>
    /// <param name="executable">The published executable to start.</param>
    /// <param name="folder">Where the self-check writes its pictures and summary.</param>
    /// <param name="mode">The rail mode to run with.</param>
    /// <param name="floatingAreaWidth">
    /// The work area width without a reserved strip, or zero when it is not known.
    /// </param>
    private static async Task<int> CheckAsync(
        string executable,
        string folder,
        RailMode mode,
        int floatingAreaWidth)
    {
        var label = mode == RailMode.Dock ? "dock" : "floating";

        if (!File.Exists(executable))
        {
            Console.Error.WriteLine(label + ": no executable at " + executable);
            return 2;
        }

        Directory.CreateDirectory(folder);

        var settingsFolder = Path.Combine(folder, "settings");
        Directory.CreateDirectory(settingsFolder);

        var settingsPath = Path.Combine(settingsFolder, SettingsFileLocation.FileName);

        // The rail is placed on the right edge with no auto-hide, so the picture is the strip
        // rather than a six-pixel sliver. Every surface is opaque, so the picture is the
        // colour the gauges are drawn on rather than a panel over whatever is behind it.
        // A colour set is seeded as well, so the pictures show the picked colours painted on
        // the strip and the card instead of only the theme's own.
        var settings = CleanerSettings.Default with
        {
            Rail = RailSettings.Default with
            {
                Enabled = true,
                Edge = RailEdge.Right,
                Mode = mode,
                AutoHide = false,
                HideInFullscreen = false,
                ExcludedApps = ExcludedFor(mode),
                Appearance = new RailAppearanceSettings { Preset = RailColorPreset.Distinct },
            },
        };

        await new JsonSettingsStore(settingsPath).SaveAsync(settings).ConfigureAwait(false);

        // The floating run starts with the probe's own window in front and listed as an
        // excluded program. Every rail window must stay hidden until that window is no longer
        // the foreground one.
        using var watch = mode == RailMode.Overlay ? new StartupWatch() : null;

        if (watch is not null && !watch.Foreground)
        {
            Console.Error.WriteLine(
                "rail: the excluded foreground window could not be put in front: " + watch.Describe());
            return 1;
        }

        Process process;

        try
        {
            var start = new ProcessStartInfo(executable)
            {
                UseShellExecute = false,
                Arguments = "--self-check \"" + folder + "\"",
                RedirectStandardOutput = true,
                RedirectStandardError = true,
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

        watch?.Attach(process.Id);

        using (process)
        {
            // The program's own words are the only account of a run that ends before the
            // summary. Both streams are drained while it works, so a long message cannot fill
            // a pipe and stall the process being watched.
            var output = process.StandardOutput.ReadToEndAsync();
            var errors = process.StandardError.ReadToEndAsync();

            var exited = await WaitForExitAsync(process, RunTimeout).ConfigureAwait(false);

            if (!exited)
            {
                // A program that never exits leaves its rail and icon behind for the rest of
                // the run, so it is closed here rather than waited on.
                TryCloseMainWindow(process);
            }

            var log = (await output.ConfigureAwait(false)) + (await errors.ConfigureAwait(false));

            if (log.Length > 0)
            {
                await File.WriteAllTextAsync(Path.Combine(folder, "program.log"), log)
                    .ConfigureAwait(false);
            }

            if (!exited)
            {
                Console.Error.WriteLine("rail: the program did not finish within " + RunTimeout);
                PrintDiagnostics(folder);
                return 1;
            }
        }

        watch?.Stop();

        var summaryPath = Path.Combine(folder, "summary.txt");

        if (!File.Exists(summaryPath))
        {
            Console.Error.WriteLine("rail: the program wrote no summary at " + summaryPath);
            PrintDiagnostics(folder);
            return 1;
        }

        var summary = await File.ReadAllTextAsync(summaryPath).ConfigureAwait(false);

        foreach (var line in summary.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            Console.WriteLine("rail[" + label + "]: " + line);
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

        if (summary.Contains("problem=", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("rail: the summary reports a problem");
            return 1;
        }

        if (mode == RailMode.Overlay)
        {
            var probeReport = watch?.Describe() ?? "not reported";
            Console.WriteLine("rail[" + label + "]: rail-startup-probe=" + probeReport);

            if (watch is null
                || !watch.Foreground
                || watch.Leaked
                || !watch.Allowed
                || !(watch.MainSeen || watch.Released))
            {
                Console.Error.WriteLine(
                    "rail: the excluded foreground window did not hold the rail hidden until the program's main window took over: "
                    + probeReport);
                return 1;
            }

            var startup = ReadFields(summary, "rail-startup=");

            if (startup is null
                || !startup.TryGetValue("excluded", out var startupExcluded)
                || startupExcluded != "yes"
                || !startup.TryGetValue("hidden", out var startupHidden)
                || startupHidden != "yes"
                || !startup.TryGetValue("visible", out var startupVisible)
                || startupVisible != "0"
                || !startup.TryGetValue("resumed", out var startupResumed)
                || startupResumed != "yes")
            {
                Console.Error.WriteLine(
                    "rail: the rail reported a visible window before the foreground policy allowed it: "
                    + Summarise(startup));
                return 1;
            }
        }

        if (ReadFields(summary, "rail-tree=") is not { } tree)
        {
            Console.Error.WriteLine("rail: the summary does not describe the rail's content");
            return 1;
        }

        if (!tree.TryGetValue("gauges", out var gauges)
            || !TryParseRatio(gauges, out var drawn, out _)
            || drawn < 4)
        {
            Console.Error.WriteLine(
                "rail: the strip reports " + (gauges ?? "no gauges")
                + ", so its gauges were not laid out");
            return 1;
        }

        if (!TryParseSize(tree, "root", out var rootWidth, out var rootHeight)
            || !TryParseSize(tree, "strip", out var stripWidth, out var stripHeight))
        {
            Console.Error.WriteLine("rail: the summary does not measure the strip against its window");
            return 1;
        }

        // The strip is pinned to the window it is drawn in. A strip wider or taller than
        // that window is content hanging outside its own surface: the window draws a blank
        // frame and the part that matters is clipped away.
        if (stripWidth > rootWidth + 1 || stripHeight > rootHeight + 1)
        {
            Console.Error.WriteLine(
                "rail: the strip is " + stripWidth.ToString(CultureInfo.InvariantCulture) + "x"
                + stripHeight.ToString(CultureInfo.InvariantCulture)
                + " inside a " + rootWidth.ToString(CultureInfo.InvariantCulture) + "x"
                + rootHeight.ToString(CultureInfo.InvariantCulture)
                + " window, so part of it is outside the surface it is drawn on");
            return 1;
        }

        // A rail that paints its readings in colours nobody can see is not readable however
        // well it is laid out. The app resolves black, white and a panel-matching colour
        // against both themes and reports the arithmetic here; the picture cannot show it.
        var colours = ReadValue(summary, "rail-colours=");

        if (colours is not { } reported || !reported.StartsWith("ok", StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                "rail: the saved colours do not meet the contrast floor: "
                + (colours ?? "not reported"));
            return 1;
        }

        // Paging is the only way to reach readings past the third. A strip whose viewport
        // never moves reports the row it could not reach, and this line says where it stopped.
        if (ReadValue(summary, "side-scroll=") is not { } scroll)
        {
            Console.Error.WriteLine("rail: the summary does not report whether the strip can page");
            return 1;
        }

        if (!scroll.StartsWith("ok", StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                "rail: the strip could not page to its last reading: " + scroll);
            return 1;
        }

        // The open states are photographed as well. A strip that draws is not a card that draws:
        // the card, the sheet and the dark theme were the three states nobody had pictured when
        // the first preview shipped with empty space and a light panel in the dark theme.
        var card = ReadFields(summary, "rail-card=");

        if (card is null
            || !TryParse(card, "width", out var cardWidth)
            || !TryParse(card, "height", out var cardHeight)
            || !TryParse(card, "colours", out var cardColours)
            || cardWidth < 100
            || cardHeight < 80
            || cardColours < 20)
        {
            Console.Error.WriteLine(
                "rail: the card was not pictured as a drawn surface: " + Summarise(card));
            return 1;
        }

        // The card is a window of its own, sized to its own content. A card as tall as the
        // screen is the old shared window with a card's worth of text in it, which is the
        // whole-screen pale panel this check exists to keep out of a release.
        if (cardHeight > 400)
        {
            Console.Error.WriteLine(
                "rail: the card is " + cardHeight.ToString(CultureInfo.InvariantCulture)
                + " pixels tall, so its window is not sized to its content");
            return 1;
        }

        // A compact side card is narrow, sits beside the strip rather than over it, and stays
        // inside the work area. The figures are DIPs, so the limits do not move with the scale.
        if (ReadValue(summary, "side-card=") is not { } cardShape)
        {
            Console.Error.WriteLine("rail: the summary does not report the card's shape");
            return 1;
        }

        if (!cardShape.StartsWith("ok", StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                "rail: the side card is not a compact card beside the strip: " + cardShape);
            return 1;
        }

        var diskCard = ReadFields(summary, "rail-card-disk=");

        if (diskCard is null
            || !TryParse(diskCard, "width", out var diskWidth)
            || !TryParse(diskCard, "colours", out var diskColours)
            || diskWidth < 100
            || diskColours < 16)
        {
            Console.Error.WriteLine(
                "rail: the disk card was not pictured as a drawn surface: " + Summarise(diskCard));
            return 1;
        }

        var sheet = ReadFields(summary, "rail-sheet=");

        if (sheet is null
            || !TryParse(sheet, "width", out var sheetWidth)
            || !TryParse(sheet, "height", out var sheetHeight)
            || !TryParse(sheet, "colours", out var sheetColours)
            || sheetWidth < 100
            || sheetHeight < 60
            || sheetColours < 16)
        {
            Console.Error.WriteLine(
                "rail: the control sheet was not pictured as a drawn surface: " + Summarise(sheet));
            return 1;
        }

        if (sheetHeight > 400)
        {
            Console.Error.WriteLine(
                "rail: the control sheet is " + sheetHeight.ToString(CultureInfo.InvariantCulture)
                + " pixels tall, so its window is not sized to its content");
            return 1;
        }

        var dark = ReadFields(summary, "rail-dark=");

        if (dark is null
            || !TryParse(dark, "dark", out var darkShare)
            || darkShare < 35)
        {
            Console.Error.WriteLine(
                "rail: the dark theme did not paint the rail dark: " + Summarise(dark));
            return 1;
        }

        // The larger panel is a bounded rectangle beside the strip, not a card that grew into
        // a window. Its content has to stay inside the work area, and closing it must leave a
        // bare strip that needs a fresh dwell before a card comes back.
        var details = ReadFields(summary, "rail-details=");

        if (details is null
            || !details.TryGetValue("open", out var detailsOpen)
            || detailsOpen != "yes"
            || !details.TryGetValue("inside", out var detailsInside)
            || detailsInside != "yes"
            || !TryParse(details, "width", out var detailsWidth)
            || detailsWidth > 301
            || !TryParse(details, "height", out var detailsHeight)
            || detailsHeight > 361)
        {
            Console.Error.WriteLine(
                "rail: the reading details panel is not a bounded panel beside the strip: "
                + Summarise(details));
            return 1;
        }

        var cpuDetails = ReadFields(summary, "rail-details-cpu=");

        if (cpuDetails is null
            || !cpuDetails.TryGetValue("open", out var cpuOpen)
            || cpuOpen != "yes"
            || !cpuDetails.TryGetValue("inside", out var cpuInside)
            || cpuInside != "yes"
            || !TryParse(cpuDetails, "tiles", out var cpuTiles)
            || cpuTiles != 128
            || !TryParse(cpuDetails, "height", out var cpuHeight)
            || cpuHeight > 361)
        {
            Console.Error.WriteLine(
                "rail: the processor details panel did not hold 128 tiles in a bounded panel: "
                + Summarise(cpuDetails));
            return 1;
        }

        var tiles = ReadFields(summary, "rail-details-tiles=");

        if (tiles is null
            || ReadValue(summary, "rail-details-tiles=") is not { } tileVerdict
            || !tileVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !TryParse(tiles, "count", out var tileCount)
            || tileCount != 128
            || !TryParse(tiles, "laidout", out var tileLaidOut)
            || tileLaidOut != 128
            || !TryParse(tiles, "rows", out var tileRows)
            || tileRows < 2
            || !TryParse(tiles, "clipped", out var tileClipped)
            || tileClipped != 0
            || !TryParse(tiles, "overlaps", out var tileOverlaps)
            || tileOverlaps != 0
            || !tiles.TryGetValue("scrollable", out var tileScrollable)
            || tileScrollable != "yes"
            || !tiles.TryGetValue("last", out var tileLast)
            || tileLast != "yes")
        {
            Console.Error.WriteLine(
                "rail: the processor tiles did not all land in distinct bounds with the last row reachable: "
                + Summarise(tiles));
            return 1;
        }

        var fitCard = ReadFields(summary, "rail-fit-card=");

        if (fitCard is null
            || ReadValue(summary, "rail-fit-card=") is not { } fitCardVerdict
            || !fitCardVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !fitCard.TryGetValue("inside", out var fitCardInside)
            || fitCardInside != "yes"
            || !fitCard.TryGetValue("client", out var fitCardClient)
            || fitCardClient != "yes"
            || !fitCard.TryGetValue("content", out var fitCardContent)
            || fitCardContent != "yes"
            || !fitCard.TryGetValue("source", out var fitCardSource)
            || fitCardSource != "no"
            || !fitCard.TryGetValue("strip", out var fitCardStrip)
            || fitCardStrip != "no")
        {
            Console.Error.WriteLine(
                "rail: the card did not fit the narrow work area at 200% text: " + Summarise(fitCard));
            return 1;
        }

        var fitDetails = ReadFields(summary, "rail-fit-details=");

        if (fitDetails is null
            || ReadValue(summary, "rail-fit-details=") is not { } fitDetailsVerdict
            || !fitDetailsVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !fitDetails.TryGetValue("inside", out var fitDetailsInside)
            || fitDetailsInside != "yes"
            || !fitDetails.TryGetValue("client", out var fitDetailsClient)
            || fitDetailsClient != "yes"
            || !fitDetails.TryGetValue("content", out var fitDetailsContent)
            || fitDetailsContent != "yes"
            || !fitDetails.TryGetValue("close", out var fitDetailsClose)
            || fitDetailsClose != "yes"
            || !fitDetails.TryGetValue("strip", out var fitDetailsStrip)
            || fitDetailsStrip != "no"
            || !fitDetails.TryGetValue("clipped", out var fitDetailsClipped)
            || fitDetailsClipped != "0"
            || !fitDetails.TryGetValue("overlaps", out var fitDetailsOverlaps)
            || fitDetailsOverlaps != "0")
        {
            Console.Error.WriteLine(
                "rail: the details panel did not fit the narrow short work area at 200% text: "
                + Summarise(fitDetails));
            return 1;
        }

        var skipCard = ReadFields(summary, "rail-fit-card-skip=");

        if (skipCard is null
            || ReadValue(summary, "rail-fit-card-skip=") is not { } skipCardVerdict
            || !skipCardVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !skipCard.TryGetValue("visible", out var skipCardVisible)
            || skipCardVisible != "no"
            || !skipCard.TryGetValue("source", out var skipCardSource)
            || skipCardSource != "no")
        {
            Console.Error.WriteLine(
                "rail: a hover card that could not fit the tiny work area was not skipped: "
                + Summarise(skipCard));
            return 1;
        }

        var fallbackDetails = ReadFields(summary, "rail-fit-details-fallback=");

        if (fallbackDetails is null
            || ReadValue(summary, "rail-fit-details-fallback=") is not { } fallbackDetailsVerdict
            || !fallbackDetailsVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !fallbackDetails.TryGetValue("inside", out var fallbackDetailsInside)
            || fallbackDetailsInside != "yes"
            || !fallbackDetails.TryGetValue("client", out var fallbackDetailsClient)
            || fallbackDetailsClient != "yes"
            || !fallbackDetails.TryGetValue("content", out var fallbackDetailsContent)
            || fallbackDetailsContent != "yes"
            || !fallbackDetails.TryGetValue("close", out var fallbackDetailsClose)
            || fallbackDetailsClose != "yes"
            || !fallbackDetails.TryGetValue("workarea", out var fallbackDetailsWorkArea)
            || fallbackDetailsWorkArea != "yes"
            || !fallbackDetails.TryGetValue("scrollable", out var fallbackDetailsScrollable)
            || fallbackDetailsScrollable != "yes"
            || !fallbackDetails.TryGetValue("clipped", out var fallbackDetailsClipped)
            || fallbackDetailsClipped != "0"
            || !fallbackDetails.TryGetValue("overlaps", out var fallbackDetailsOverlaps)
            || fallbackDetailsOverlaps != "0")
        {
            Console.Error.WriteLine(
                "rail: the details panel did not fall back to the whole tiny work area with scrolling: "
                + Summarise(fallbackDetails));
            return 1;
        }

        var fallbackActions = ReadFields(summary, "rail-fit-actions=");

        if (fallbackActions is null
            || ReadValue(summary, "rail-fit-actions=") is not { } fallbackActionsVerdict
            || !fallbackActionsVerdict.StartsWith("ok", StringComparison.Ordinal)
            || !fallbackActions.TryGetValue("inside", out var fallbackActionsInside)
            || fallbackActionsInside != "yes"
            || !fallbackActions.TryGetValue("client", out var fallbackActionsClient)
            || fallbackActionsClient != "yes"
            || !fallbackActions.TryGetValue("content", out var fallbackActionsContent)
            || fallbackActionsContent != "yes"
            || !fallbackActions.TryGetValue("last", out var fallbackActionsLast)
            || fallbackActionsLast != "yes"
            || !fallbackActions.TryGetValue("workarea", out var fallbackActionsWorkArea)
            || fallbackActionsWorkArea != "yes"
            || !TryParse(fallbackActions, "controls", out var fallbackActionsControls)
            || fallbackActionsControls <= 0)
        {
            Console.Error.WriteLine(
                "rail: the actions panel did not fall back to the whole tiny work area with all controls reachable: "
                + Summarise(fallbackActions));
            return 1;
        }

        var closed = ReadValue(summary, "rail-details-closed=");

        if (closed is null
            || !closed.Contains("open=no", StringComparison.Ordinal)
            || !closed.Contains("fresh=yes", StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                "rail: the details panel did not close to a bare strip with a fresh dwell: "
                + (closed ?? "not reported"));
            return 1;
        }

        var detailsClean = ReadValue(summary, "rail-details-clean=");

        if (detailsClean != "none")
        {
            Console.Error.WriteLine(
                "rail: a details control started a cleanup: " + (detailsClean ?? "not reported"));
            return 1;
        }

        // The keyboard path offers Reading details before Settings, replaces the action rows
        // with the eligible readings in strip order plus Back, and moves focus to Close.
        var chooser = ReadFields(summary, "rail-details-chooser=");

        if (chooser is null
            || !chooser.TryGetValue("order", out var chooserOrder)
            || chooserOrder != "yes"
            || !chooser.TryGetValue("names", out var chooserNames)
            || chooserNames != "yes"
            || !chooser.TryGetValue("pressed", out var chooserPressed)
            || chooserPressed != "yes")
        {
            Console.Error.WriteLine(
                "rail: the keyboard reading list was not offered before Settings: "
                + Summarise(chooser));
            return 1;
        }

        var keyboardDetails = ReadFields(summary, "rail-details-keyboard=");

        if (keyboardDetails is null
            || !keyboardDetails.TryGetValue("open", out var keyboardOpen)
            || keyboardOpen != "yes"
            || !keyboardDetails.TryGetValue("keyboard", out var keyboardHeld)
            || keyboardHeld is not ("yes" or "unprovable")
            || !keyboardDetails.TryGetValue("focus", out var keyboardFocus)
            || keyboardFocus != "yes")
        {
            Console.Error.WriteLine(
                "rail: the keyboard details panel did not open with focus on Close: "
                + Summarise(keyboardDetails));
            return 1;
        }

        if (keyboardHeld == "unprovable")
        {
            Console.WriteLine("rail: keyboard handoff unprovable on this machine");
        }

        var keyboardClosed = ReadFields(summary, "rail-details-keyboard-closed=");

        if (keyboardClosed is null
            || !keyboardClosed.TryGetValue("open", out var keyboardClosedOpen)
            || keyboardClosedOpen != "no"
            || !keyboardClosed.TryGetValue("pressed", out var keyboardClosePressed)
            || keyboardClosePressed != "yes")
        {
            Console.Error.WriteLine(
                "rail: the keyboard details panel did not close by its Close button: "
                + Summarise(keyboardClosed));
            return 1;
        }

        // Settings from the rail's own actions opens the hidden main window on its Settings
        // page, in the rail's category, even after the page was moved to General.
        var settingsLine = ReadFields(summary, "rail-settings=");

        if (settingsLine is null
            || !settingsLine.TryGetValue("open", out var settingsOpen)
            || settingsOpen != "yes"
            || !settingsLine.TryGetValue("hidden", out var settingsHidden)
            || settingsHidden != "yes"
            || !settingsLine.TryGetValue("page", out var settingsPage)
            || settingsPage != "yes"
            || !settingsLine.TryGetValue("general", out var settingsGeneral)
            || settingsGeneral != "yes"
            || !settingsLine.TryGetValue("category", out var settingsCategory)
            || settingsCategory != "yes"
            || !settingsLine.TryGetValue("pressed", out var settingsPressed)
            || settingsPressed != "yes")
        {
            Console.Error.WriteLine(
                "rail: selecting Settings did not open the main window on its rail category: "
                + Summarise(settingsLine));
            return 1;
        }

        // A queued publication after Exit must not draw, and disposal must clear the history
        // and stop every timer.
        var exit = ReadFields(summary, "rail-exit=");

        if (exit is null
            || !exit.TryGetValue("queued", out var exitQueued)
            || exitQueued != "yes"
            || !exit.TryGetValue("rendered", out var exitRendered)
            || exitRendered != "no"
            || !exit.TryGetValue("before", out var exitBefore)
            || !int.TryParse(exitBefore, NumberStyles.Integer, CultureInfo.InvariantCulture, out var exitBeforeCount)
            || exitBeforeCount <= 0
            || !exit.TryGetValue("history", out var exitHistory)
            || exitHistory != "0"
            || !exit.TryGetValue("timers", out var exitTimers)
            || exitTimers != "stopped")
        {
            Console.Error.WriteLine(
                "rail: disposal did not drain the queued work and history: "
                + Summarise(exit));
            return 1;
        }

        var detailsPicture = ReadFields(summary, "rail-details-picture=");

        if (detailsPicture is null
            || !TryParse(detailsPicture, "width", out var detailsPictureWidth)
            || !TryParse(detailsPicture, "height", out var detailsPictureHeight)
            || !TryParse(detailsPicture, "colours", out var detailsPictureColours)
            || detailsPictureWidth < 200
            || detailsPictureHeight < 120
            || detailsPictureColours < 20)
        {
            Console.Error.WriteLine(
                "rail: the reading details panel was not pictured as a drawn surface: "
                + Summarise(detailsPicture));
            return 1;
        }

        var cpuDetailsPicture = ReadFields(summary, "rail-details-cpu-picture=");

        if (cpuDetailsPicture is null
            || !TryParse(cpuDetailsPicture, "width", out var cpuPictureWidth)
            || !TryParse(cpuDetailsPicture, "colours", out var cpuPictureColours)
            || cpuPictureWidth < 200
            || cpuPictureColours < 20)
        {
            Console.Error.WriteLine(
                "rail: the processor details panel was not pictured as a drawn surface: "
                + Summarise(cpuDetailsPicture));
            return 1;
        }

        if (mode == RailMode.Dock)
        {
            if (ReadValue(summary, "rail-mode=") is not { } modeName
                || modeName is not ("dock" or "float"))
            {
                Console.Error.WriteLine(
                    "rail: the dock run did not report which mode the rail is in");
                return 1;
            }

            if (modeName == "float")
            {
                // A refusal is a valid answer on a machine whose shell will not hold the edge,
                // and this run still proves the rail drew after the refusal. It is reported
                // rather than swallowed, so nobody reads a pass as a successful reservation.
                Console.WriteLine("rail: the shell refused the strip, so the docked run floated");
            }
            else
            {
                var area = ReadWorkAreaWidth(summaryPath);

                // The compact strip is 38 DIPs wide at 100%. The threshold is below that so a
                // real reservation always reads as a shrink, while a refusal (which leaves the
                // work area unchanged) still fails.
                if (floatingAreaWidth > 0 && (area <= 0 || area > floatingAreaWidth - 30))
                {
                    Console.Error.WriteLine(
                        "rail: the rail reports a reserved strip but the work area is "
                        + area.ToString(CultureInfo.InvariantCulture) + " wide against "
                        + floatingAreaWidth.ToString(CultureInfo.InvariantCulture)
                        + " before it, so the strip was not reserved");
                    return 1;
                }

                Console.WriteLine(
                    "rail: the strip is reserved and the work area is "
                    + area.ToString(CultureInfo.InvariantCulture) + " wide against "
                    + floatingAreaWidth.ToString(CultureInfo.InvariantCulture) + " before it");
            }
        }

        Console.WriteLine(
            "rail: appeared at "
            + measured.Width.ToString(CultureInfo.InvariantCulture) + "x"
            + measured.Height.ToString(CultureInfo.InvariantCulture)
            + " with " + measured.Colours.ToString(CultureInfo.InvariantCulture) + " colours, "
            + measured.Vivid.ToString(CultureInfo.InvariantCulture) + "% in colour");

        return 0;
    }

    /// <summary>Reads the value after a prefix from the first line that starts with it.</summary>
    /// <param name="summary">The self-check's summary text.</param>
    /// <param name="prefix">The line's leading text, including its equals sign.</param>
    /// <returns>The rest of the line, or null when the line is absent.</returns>
    private static string? ReadValue(string summary, string prefix)
    {
        foreach (var line in summary.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (line.StartsWith(prefix, StringComparison.Ordinal))
            {
                return line[prefix.Length..];
            }
        }

        return null;
    }

    /// <summary>Reads the work area width a self-check summary reported.</summary>
    /// <param name="summaryPath">The summary file.</param>
    /// <returns>The width in pixels, or zero when it was not reported.</returns>
    private static int ReadWorkAreaWidth(string summaryPath)
    {
        if (!File.Exists(summaryPath))
        {
            return 0;
        }

        var text = File.ReadAllText(summaryPath);

        foreach (var line in text.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (!line.StartsWith("display=", StringComparison.Ordinal))
            {
                continue;
            }

            foreach (var field in line["display=".Length..].Split(' ', StringSplitOptions.RemoveEmptyEntries))
            {
                var parts = field.Split('x');

                if (parts.Length == 2
                    && int.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out var width)
                    && int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out _))
                {
                    return width;
                }
            }
        }

        return 0;
    }

    /// <summary>Reads the fields of the first summary line that starts with a prefix.</summary>
    /// <param name="summary">The self-check's summary text.</param>
    /// <param name="prefix">The line's leading text, including its equals sign.</param>
    /// <returns>The fields, or null when the line is absent.</returns>
    private static Dictionary<string, string>? ReadFields(string summary, string prefix)
    {
        foreach (var line in summary.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (!line.StartsWith(prefix, StringComparison.Ordinal))
            {
                continue;
            }

            var values = new Dictionary<string, string>(StringComparer.Ordinal);

            foreach (var field in line[prefix.Length..].Split(' ', StringSplitOptions.RemoveEmptyEntries))
            {
                var separator = field.IndexOf('=', StringComparison.Ordinal);

                if (separator > 0)
                {
                    values[field[..separator]] = field[(separator + 1)..];
                }
            }

            return values;
        }

        return null;
    }

    /// <summary>Renders a measured line for an error message.</summary>
    /// <param name="values">The fields of the line, or null when it was absent.</param>
    /// <returns>The fields as text.</returns>
    private static string Summarise(Dictionary<string, string>? values) =>
        values is null
            ? "the summary has no such line"
            : string.Join(" ", values.Select(pair => pair.Key + "=" + pair.Value));

    private static bool TryParseRatio(string text, out int first, out int second)
    {
        first = 0;
        second = 0;

        var parts = text.Split('/');

        return parts.Length == 2
            && int.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out first)
            && int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out second);
    }

    private static bool TryParseSize(
        Dictionary<string, string> values,
        string key,
        out int width,
        out int height)
    {
        width = 0;
        height = 0;

        if (!values.TryGetValue(key, out var text))
        {
            return false;
        }

        var parts = text.Split('x');

        return parts.Length == 2
            && int.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out width)
            && int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out height);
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
                || !TryParse(values, "dark", out var dark)
                || !TryParse(values, "vivid", out var vivid))
            {
                return null;
            }

            // A side rail is tall and narrow; a top rail is the reverse. The compact side rail
            // is three rows high, so 200 pixels is no longer the figure that tells a strip from
            // a window: the long side stays a strip, and the short side is bounded as well so a
            // full desktop does not pass as an edge.
            var shaped = width >= 8 && width <= 160 && height >= 100
                || height >= 8 && height <= 96 && width >= 100;

            return new RailRender(width, height, colours, dark, vivid, shaped);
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

    /// <summary>Prints what a run left behind when it ended without a summary.</summary>
    /// <param name="folder">The run's folder.</param>
    /// <remarks>
    /// A process can end before it writes anything it was asked for, and the exit code alone
    /// does not say where. The step marker names the operation it was on, the crash file holds
    /// the exception when one was raised, and the program log holds whatever it printed.
    /// </remarks>
    private static void PrintDiagnostics(string folder)
    {
        foreach (var name in new[] { "step.txt", "crash.txt", "program.log" })
        {
            var path = Path.Combine(folder, name);

            if (!File.Exists(path))
            {
                continue;
            }

            Console.Error.WriteLine("rail: " + name + ":");

            foreach (var line in File.ReadLines(path))
            {
                Console.Error.WriteLine("  " + line);
            }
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
    private readonly record struct RailRender(
        int Width,
        int Height,
        int Colours,
        int Dark,
        int Vivid,
        bool Shaped);
}
