using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using Microsoft.UI.Xaml.Controls;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Views;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace NorlithCleaner.Diagnostics;

/// <summary>
/// Shows every page of the window and writes an image of it as it appears on screen.
/// </summary>
/// <remarks>
/// <para>
/// This exists because a build machine can compile a window it has never shown. The XAML can
/// parse, every resource key can resolve, and the first person to see the result is the one
/// who installs it. Running the published program with <c>--self-check &lt;folder&gt;</c>
/// puts each page on screen, captures the window, and leaves three pictures behind that can
/// be looked at without trusting a log line.
/// </para>
/// <para>
/// The picture is taken from the screen rather than from the visual tree. A render of the
/// element tree leaves out everything the window manager draws behind it — the backdrop, the
/// frame, the title bar — so a transparent surface comes out black and the navigation bar of
/// this program would be missing from its own picture. Copying the pixels the window occupies
/// on screen shows what a person looking at the machine would see, and proves the window was
/// really there.
/// </para>
/// <para>
/// The image is taken after the navigation has settled, because the pages arrive with an
/// entrance transition and a picture of the first frame of an animation shows a page that is
/// half way in. The pages are opened the way the menu opens them, so the Settings page's own
/// work runs too: on a machine where the sign-in task and the settings file disagree, this run
/// writes the machine's answer back. Nothing else here changes a setting, runs a memory
/// operation or talks to the network.
/// </para>
/// </remarks>
internal static partial class SelfCheck
{
    /// <summary>The switch that asks for this run.</summary>
    public const string Argument = "--self-check";

    /// <summary>The file the result is written to inside the folder.</summary>
    public const string SummaryFileName = "summary.txt";

    /// <summary>The file a crash writes, when the process dies before the summary.</summary>
    public const string CrashFileName = "crash.txt";

    /// <summary>The file that names the step the run was on when it stopped.</summary>
    public const string StepFileName = "step.txt";

    /// <summary>
    /// How long a page has to appear and then to finish what it started doing when it appeared.
    /// </summary>
    private static readonly TimeSpan PageTimeout = TimeSpan.FromSeconds(15);

    /// <summary>The name of the rail picture in the folder.</summary>
    private const string RailImageName = "rail.png";

    /// <summary>The rail pictured again after the click path has taken the keyboard.</summary>
    private const string RailActivatedImageName = "rail-activated.png";

    /// <summary>The rail asked to draw itself, rather than the screen copied where it sits.</summary>
    private const string RailDrawnImageName = "rail-drawn.png";

    /// <summary>The rail with one gauge's card open.</summary>
    private const string RailCardImageName = "rail-card.png";

    /// <summary>The compact card for the disk reading, so the one-line detail is pictured.</summary>
    private const string RailCardDiskImageName = "rail-card-disk.png";

    /// <summary>The Settings page on its rail category, which is one of four.</summary>
    private const string RailSettingsImageName = "settings-rail.png";

    /// <summary>The Settings page on the rail's appearance controls.</summary>
    private const string RailAppearanceImageName = "settings-appearance.png";

    /// <summary>The rail with the control sheet open.</summary>
    private const string RailSheetImageName = "rail-sheet.png";

    /// <summary>The rail's card in the dark theme.</summary>
    private const string RailDarkImageName = "rail-dark.png";

    /// <summary>The larger panel for one reading.</summary>
    private const string RailDetailsImageName = "rail-details.png";

    /// <summary>The larger panel with a full 128-processor list, which scrolls.</summary>
    private const string RailDetailsCpuImageName = "rail-details-cpu.png";

    /// <summary>The whole desktop, in the folder.</summary>
    private const string DesktopImageName = "desktop.png";

    /// <summary>The screen width in pixels, as the window manager reports it.</summary>
    private const int SmCxScreen = 0;

    /// <summary>The screen height in pixels, as the window manager reports it.</summary>
    private const int SmCyScreen = 1;

    /// <summary>Stops the sampler after this many distinct colours have been seen.</summary>
    private const int ColourCap = 512;

    /// <summary>Copies the pixels, not just the window's shape.</summary>
    private const uint BitBltSourceCopy = 0x00CC0020;

    /// <summary>Includes whatever is layered over the window's area.</summary>
    private const uint BitBltCaptureBlt = 0x40000000;

    /// <summary>Asks a window for everything it draws, including what the compositor draws.</summary>
    private const uint PrintWindowFullContent = 0x00000002;

    /// <summary>Reads bits in the device's colour order rather than a palette.</summary>
    private const uint DibRgbColours = 0;

    /// <summary>The visible frame, without the invisible border a window is resized by.</summary>
    private const uint DwmExtendedFrameBounds = 9;

    /// <summary>Reads the folder from a command line, or null when the switch is absent.</summary>
    /// <param name="arguments">The process's arguments, as the runtime reports them.</param>
    public static string? FolderFrom(string[] arguments)
    {
        ArgumentNullException.ThrowIfNull(arguments);

        for (var index = 0; index < arguments.Length - 1; index++)
        {
            if (string.Equals(arguments[index], Argument, StringComparison.Ordinal)
                && !string.IsNullOrWhiteSpace(arguments[index + 1]))
            {
                return arguments[index + 1];
            }
        }

        return null;
    }

    /// <summary>Writes whatever ends the process where the self-check's folder can show it.</summary>
    /// <param name="folder">The self-check folder, or null when this is not a self-check run.</param>
    /// <remarks>
    /// A run that dies leaves no summary, and an exit with no evidence is the same as an
    /// unexplained failure. These handlers write the exception before the process goes, so
    /// the next run of the probe can name what happened instead of only that nothing happened.
    /// They never mark the exception handled: the program still ends the way it would have.
    /// </remarks>
    public static void WatchForCrash(string? folder)
    {
        if (folder is null)
        {
            return;
        }

        static void Write(string folder, string text)
        {
            try
            {
                Directory.CreateDirectory(folder);
                File.AppendAllText(
                    Path.Combine(folder, CrashFileName),
                    DateTime.UtcNow.ToString("O", CultureInfo.InvariantCulture) + " " + text
                    + Environment.NewLine);
            }
            catch (Exception exception) when (
                exception is IOException or UnauthorizedAccessException or NotSupportedException)
            {
                // A crash log that cannot be written must not start a second crash.
            }
        }

        AppDomain.CurrentDomain.UnhandledException += (_, args) =>
            Write(folder, "appdomain: " + args.ExceptionObject);

        if (Application.Current is { } application)
        {
            application.UnhandledException += (_, args) =>
                Write(folder, "xaml: " + args.Message + Environment.NewLine + args.Exception);
        }
    }

    /// <summary>Records the step a run has reached, so a crash still says where it was.</summary>
    /// <param name="folder">The self-check folder.</param>
    /// <param name="step">A short name for the operation about to run.</param>
    private static void Mark(string folder, string step)
    {
        try
        {
            File.WriteAllText(Path.Combine(folder, StepFileName), step);
        }
        catch (Exception exception) when (
            exception is IOException or UnauthorizedAccessException or NotSupportedException)
        {
            // The marker is evidence for a failure, never the reason for one.
        }
    }

    /// <summary>
    /// Walks the window's navigation, captures each page, and writes the images and a summary.
    /// </summary>
    /// <param name="navigation">The window's navigation view, which holds the pages.</param>
    /// <param name="window">The window the navigation is in, which is what gets captured.</param>
    /// <param name="folder">Where the images and the summary are written.</param>
    /// <param name="trayAvailable">Whether the notification-area icon was created.</param>
    /// <param name="trayRestarted">
    /// Whether the icon came back after the Explorer-restart message, or null when there was
    /// no icon to ask.
    /// </param>
    /// <param name="rail">
    /// The rail window, or null when the rail is off. A window that is not the main one is not
    /// reachable from the navigation view, so the window itself is passed in rather than looked
    /// for: the self-check needs its handle and, when the picture is empty, what its content
    /// was laid out as.
    /// </param>
    /// <returns>Zero when every page rendered and looked like a page.</returns>
    public static async Task<int> RunAsync(
        NavigationView navigation,
        Window window,
        string folder,
        bool trayAvailable = false,
        bool? trayRestarted = null,
        string? traySetupFailure = null,
        RailWindow? rail = null)
    {
        ArgumentNullException.ThrowIfNull(navigation);
        ArgumentNullException.ThrowIfNull(window);
        ArgumentException.ThrowIfNullOrWhiteSpace(folder);

        Directory.CreateDirectory(folder);

        var summary = new StringBuilder();
        var failures = 0;

        summary.AppendLine("Norlith Cleaner self-check");
        summary.AppendLine(
            "Generated: " + DateTimeOffset.Now.ToString("yyyy-MM-dd HH:mm:ss zzz", CultureInfo.InvariantCulture));

        // The icon is the program's other way in, and its recovery from an Explorer restart
        // is a message handler that nothing else exercises. A build machine has a real
        // notification area, so the handler can be run there and the answer written down.
        var restart = trayRestarted switch
        {
            null => "not-run",
            true => "ok",
            false => "failed",
        };

        summary.AppendLine("tray=" + (trayAvailable ? "added" : "unavailable"));
        summary.AppendLine("tray-restart=" + restart);

        if (traySetupFailure is not null)
        {
            summary.AppendLine("tray-setup=" + traySetupFailure);
        }

        // Which file this program believes it is. The sign-in task is compared against it, and
        // this summary stays on the machine that ran the check, so recording it here does not
        // touch the promise that the copied diagnostics carry no path.
        summary.AppendLine("program=" + Environment.ProcessPath);

        if (trayAvailable && trayRestarted != true)
        {
            summary.AppendLine(
                "problem=tray the icon did not come back after the Explorer-restart message"
                + (traySetupFailure is null ? string.Empty : " (" + traySetupFailure + ")"));
            failures++;
        }

        foreach (var item in navigation.MenuItems.OfType<NavigationViewItem>())
        {
            var name = item.Tag as string ?? "page";

            try
            {
                navigation.SelectedItem = item;
                await WaitForPageAsync(navigation, MainWindow.PageFor(item.Tag as string));

                var path = Path.Combine(folder, name + ".png");
                var rendered = await CaptureAsync(window, path);

                summary.AppendLine(
                    "page=" + name
                    + " width=" + rendered.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + rendered.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + rendered.Bytes.ToString(CultureInfo.InvariantCulture));

                // A page is a window of controls: text, borders, a background, a selection
                // indicator. A handful of shades means a blank rectangle, which is a window
                // that rendered nothing rather than a page that looks wrong.
                if (rendered.Width < 600 || rendered.Height < 400 || rendered.Colours < 8)
                {
                    summary.AppendLine(
                        "problem=" + name + " rendered only " + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + rendered.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + rendered.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }
            }
            catch (Exception exception) when (exception is not OutOfMemoryException)
            {
                summary.AppendLine("problem=" + name + " " + exception.GetType().Name + ": " + exception.Message);
                failures++;
            }
        }

        // The rail's settings are one category of four now, so a picture of the page as it
        // opens would never show the controls the rail depends on. The page is brought to that
        // category the way the rail's own Settings command does it, and the picture has to
        // show it there: the settings page opening on its first category while the summary
        // claims the rail's would be a picture of the wrong thing.
        if (navigation.Content is Frame settingsFrame && settingsFrame.Content is SettingsPage settingsPage)
        {
            try
            {
                Mark(folder, "settings: rail category");
                settingsPage.ShowRailCategory();
                await Task.Delay(400);

                var railSettings = await CaptureAsync(window, Path.Combine(folder, RailSettingsImageName));

                summary.AppendLine(
                    "page=settings-rail"
                    + " width=" + railSettings.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + railSettings.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + railSettings.Colours.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + railSettings.Bytes.ToString(CultureInfo.InvariantCulture));

                if (!settingsPage.ShowsRailCategory)
                {
                    summary.AppendLine("problem=settings-rail did not open on the rail's category");
                    failures++;
                }

                if (railSettings.Width < 600 || railSettings.Height < 400 || railSettings.Colours < 8)
                {
                    summary.AppendLine(
                        "problem=settings-rail rendered only "
                        + railSettings.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + railSettings.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + railSettings.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }

                // The colours live below the activation controls, so the category picture is
                // of the top of the page. This second picture is of the controls themselves:
                // a swatch row and the light-and-dark preview are what the gate has to see.
                Mark(folder, "settings: rail appearance");
                settingsPage.ShowAppearanceForCheck();
                await Task.Delay(400);

                var appearance = await CaptureAsync(window, Path.Combine(folder, RailAppearanceImageName));

                summary.AppendLine(
                    "page=settings-appearance"
                    + " width=" + appearance.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + appearance.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + appearance.Colours.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + appearance.Bytes.ToString(CultureInfo.InvariantCulture));

                if (appearance.Colours < 20)
                {
                    summary.AppendLine(
                        "problem=settings-appearance rendered only "
                        + appearance.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours, so the swatches or the preview were not drawn");
                    failures++;
                }
            }
            catch (Exception exception) when (exception is not OutOfMemoryException)
            {
                summary.AppendLine(
                    "problem=settings-rail " + exception.GetType().Name + ": " + exception.Message);
                failures++;
            }
        }

        // The rail is a window of its own, so it is captured by handle after the pages. It is
        // captured rather than assumed because a strip that draws nothing is indistinguishable
        // from a strip that draws a background: the colour count is what tells them apart.
        if (rail is not null && rail.Handle != 0)
        {
            try
            {
                // The display the rail was placed on is part of the evidence: a rail that is
                // placed at an edge no screen has is drawn nowhere, and the picture alone
                // would blame the drawing.
                foreach (var display in RailDisplays.Read())
                {
                    summary.AppendLine(
                        "display=" + display.DeviceName
                        + " " + display.X.ToString(CultureInfo.InvariantCulture)
                        + "," + display.Y.ToString(CultureInfo.InvariantCulture)
                        + " " + display.Width.ToString(CultureInfo.InvariantCulture)
                        + "x" + display.Height.ToString(CultureInfo.InvariantCulture)
                        + " scale=" + display.Scale.ToString(CultureInfo.InvariantCulture));
                }

                summary.AppendLine("rail-tree=" + rail.Describe());
                summary.AppendLine(rail.StartupForCheck());

                // The colours are a rule, not a picture: a palette that fails its contrast
                // floor looks fine in a screenshot of one reading and is unreadable on the
                // next, so the arithmetic is checked directly and the probe reads the line.
                var colours = CheckRailColours();

                summary.AppendLine(colours.Line);
                failures += colours.Failures;

                // Paging is driven through the same path the actions bubble uses. A strip that
                // cannot reach its last reading is broken even when the visible rows look
                // right, and the probe turns this line into a failure.
                if (rail.Settings.Edge != RailEdge.Top)
                {
                    summary.AppendLine(rail.SideScrollForCheck());
                }

                // The mode in force, not the stored request: a strip Windows refused leaves the
                // rail floating, and a check that asked for a strip needs to know which happened.
                summary.AppendLine(
                    "rail-mode=" + (rail.ModeInForce == RailMode.Dock ? "dock" : "float"));

                // The collapsed rail is pictured for the record before anything opens over it.
                // `match` below is reported against this and is evidence only, not a gate.
                CaptureBackground();

                Mark(folder, "rail: capture");
                var rendered = await CaptureAsync(rail.Handle, Path.Combine(folder, RailImageName));

                summary.AppendLine(
                    "rail=on"
                    + " width=" + rendered.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + rendered.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + rendered.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + rendered.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " left=" + rendered.Left.ToString(CultureInfo.InvariantCulture)
                    + " top=" + rendered.Top.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + rendered.Bytes.ToString(CultureInfo.InvariantCulture));

                // A side rail is tall and narrow; a top rail is the reverse. The compact side
                // strip is only a few rows high, so the long dimension is what says "a strip at
                // an edge" while the short one has to be a strip's width rather than a window's.
                // A figure with fewer than four shades is the background without the gauges
                // drawn on it. The coloured share is reported beside it for the record rather
                // than used as a gate: the rail follows the theme, and a light-theme rail can
                // legitimately carry very little coloured ink in a single frame.
                var shaped = rendered.Width >= 8 && rendered.Width <= 160 && rendered.Height >= 100
                    || rendered.Height >= 8 && rendered.Height <= 96 && rendered.Width >= 100;

                if (!shaped || rendered.Colours < 12)
                {
                    summary.AppendLine(
                        "problem=rail rendered " + rendered.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + rendered.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + rendered.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }

                // Not a gate, and deliberately so: this is the same window pictured again after
                // the click path has taken the keyboard. A WinUI window's content is put on the
                // screen by activation, so a rail that is blank until it is clicked would read
                // as a drawing bug in the picture above. This is the second half of the answer,
                // and it costs one more file.
                Mark(folder, "activate: click path");
                rail.ActivateForCheck();
                await Task.Delay(700);

                var activated = await CaptureAsync(
                    rail.Handle,
                    Path.Combine(folder, RailActivatedImageName));

                summary.AppendLine(
                    "rail-activated=on"
                    + " colours=" + activated.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + activated.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + activated.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + activated.Bytes.ToString(CultureInfo.InvariantCulture));
                summary.AppendLine("rail-tree-after=" + rail.Describe());

                // The states the rail spends most of its time in were never photographed, so
                // the three faults the first preview had — empty space painted beside a card,
                // an outline around the window, and a light panel under a dark theme — could
                // not be seen by a build. The card, the sheet and a card in the dark theme are
                // captured here. The card and the sheet are windows of their own now, each sized
                // to its content, so each is pictured through its own handle.
                var theme = rail.ThemeInForce;

                // A card opens under the pointer without being asked for, so it must never take
                // the keyboard. It carries WS_EX_NOACTIVATE; a panel that activated itself shows
                // up as its own window being the one in front straight afterwards.
                Mark(folder, "card: open");
                rail.ShowCardForCheck(0);
                await Task.Delay(700);

                if (rail.CardHandle != 0 && GetForegroundWindow() == rail.CardHandle)
                {
                    summary.AppendLine("problem=rail card took the keyboard when it opened");
                    failures++;
                }

                var card = await CaptureAsync(rail.CardHandle, Path.Combine(folder, RailCardImageName));

                summary.AppendLine(
                    "rail-card=on"
                    + " width=" + card.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + card.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + card.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + card.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + card.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " match=" + card.Match.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + card.Bytes.ToString(CultureInfo.InvariantCulture));

                if (card.Width < 100 || card.Height < 80 || card.Colours < 20)
                {
                    summary.AppendLine(
                        "problem=rail-card rendered " + card.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + card.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + card.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }

                // The card's rectangle is checked as well as its ink: a compact card sits
                // beside the strip and stays inside the work area, which a picture of the
                // card's own window cannot show.
                if (rail.Settings.Edge != RailEdge.Top)
                {
                    summary.AppendLine(rail.SideCardForCheck());

                    // The disk reading is the one whose detail line carries two live rates,
                    // so it is the one that proves a side card is more than its headline.
                    Mark(folder, "card: disk");
                    rail.ShowCardForItemForCheck(RailItem.Disk);
                    await Task.Delay(500);

                    var diskCard = await CaptureAsync(
                        rail.CardHandle,
                        Path.Combine(folder, RailCardDiskImageName));

                    summary.AppendLine(
                        "rail-card-disk=on"
                        + " width=" + diskCard.Width.ToString(CultureInfo.InvariantCulture)
                        + " height=" + diskCard.Height.ToString(CultureInfo.InvariantCulture)
                        + " colours=" + diskCard.Colours.ToString(CultureInfo.InvariantCulture)
                        + " dark=" + diskCard.Dark.ToString(CultureInfo.InvariantCulture)
                        + " bytes=" + diskCard.Bytes.ToString(CultureInfo.InvariantCulture));
                }

                // `match` above is evidence, not a gate: the white build desktop cannot tell a
                // near-white panel from a see-through gap, so the shape is proved by the card's
                // own window size instead.
                Mark(folder, "sheet: open");
                rail.ShowSheetForCheck();
                await Task.Delay(500);

                if (rail.SheetHandle != 0 && GetForegroundWindow() == rail.SheetHandle)
                {
                    summary.AppendLine("problem=rail sheet took the keyboard when it opened");
                    failures++;
                }

                var sheet = await CaptureAsync(rail.SheetHandle, Path.Combine(folder, RailSheetImageName));

                summary.AppendLine(
                    "rail-sheet=on"
                    + " width=" + sheet.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + sheet.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + sheet.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + sheet.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + sheet.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " match=" + sheet.Match.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + sheet.Bytes.ToString(CultureInfo.InvariantCulture));

                if (sheet.Width < 100 || sheet.Height < 60 || sheet.Colours < 16)
                {
                    summary.AppendLine(
                        "problem=rail-sheet rendered " + sheet.Colours.ToString(CultureInfo.InvariantCulture)
                        + " colours at " + sheet.Width.ToString(CultureInfo.InvariantCulture) + "x"
                        + sheet.Height.ToString(CultureInfo.InvariantCulture));
                    failures++;
                }

                // The larger panel is opened by pressing the card's own Details button, then
                // pictured and asked for its shape. A panel that opens but is not a bounded
                // rectangle would read as a card with more text on it, and a chart with no
                // line has to be told apart from a chart that was never given a reading.
                if (rail.Settings.Edge != RailEdge.Top)
                {
                    var cleans = rail.CleanCountForCheck;

                    Mark(folder, "details: card button");
                    rail.ShowCardForItemForCheck(RailItem.Disk);
                    await Task.Delay(500);
                    var cardPressed = PressButton(rail.CardDetailsButtonForCheck);
                    await Task.Delay(600);

                    if (!cardPressed)
                    {
                        summary.AppendLine("problem=the card's Details button could not be pressed");
                        failures++;
                    }

                    // The pointer wandering off the rail is not a dismissal of the panel.
                    rail.LeaveForCheck();
                    summary.AppendLine(rail.DetailsForCheck());

                    var details = await CaptureAsync(
                        rail.DetailsHandle,
                        Path.Combine(folder, RailDetailsImageName));

                    summary.AppendLine(
                        "rail-details-picture=on"
                        + " width=" + details.Width.ToString(CultureInfo.InvariantCulture)
                        + " height=" + details.Height.ToString(CultureInfo.InvariantCulture)
                        + " colours=" + details.Colours.ToString(CultureInfo.InvariantCulture)
                        + " dark=" + details.Dark.ToString(CultureInfo.InvariantCulture)
                        + " bytes=" + details.Bytes.ToString(CultureInfo.InvariantCulture));

                    if (details.Width < 200 || details.Height < 120 || details.Colours < 20)
                    {
                        summary.AppendLine(
                            "problem=rail details rendered " + details.Colours.ToString(CultureInfo.InvariantCulture)
                            + " colours at " + details.Width.ToString(CultureInfo.InvariantCulture) + "x"
                            + details.Height.ToString(CultureInfo.InvariantCulture));
                        failures++;
                    }

                    // The host does not have 128 processors, so the panel is given a fixture
                    // with that many. Its window is still bounded and its content is clipped
                    // by the panel's own scroll area rather than growing the window.
                    Mark(folder, "details: 128 processors");
                    rail.ShowDetailsForCheck(RailItem.Cpu, 128);
                    await Task.Delay(600);
                    summary.AppendLine(rail.CpuDetailsForCheck());

                    var cpuDetails = await CaptureAsync(
                        rail.DetailsHandle,
                        Path.Combine(folder, RailDetailsCpuImageName));

                    summary.AppendLine(
                        "rail-details-cpu-picture=on"
                        + " width=" + cpuDetails.Width.ToString(CultureInfo.InvariantCulture)
                        + " height=" + cpuDetails.Height.ToString(CultureInfo.InvariantCulture)
                        + " colours=" + cpuDetails.Colours.ToString(CultureInfo.InvariantCulture)
                        + " dark=" + cpuDetails.Dark.ToString(CultureInfo.InvariantCulture)
                        + " bytes=" + cpuDetails.Bytes.ToString(CultureInfo.InvariantCulture));

                    if (cpuDetails.Height > 400)
                    {
                        summary.AppendLine(
                            "problem=rail details with 128 processors grew to "
                            + cpuDetails.Height.ToString(CultureInfo.InvariantCulture)
                            + " pixels tall instead of scrolling");
                        failures++;
                    }

                    // Every tile has to land in its own cell and the last row has to be
                    // reachable by scrolling; a grid with no row definitions lays the last
                    // 124 tiles on top of the first four and still counts 128 inputs.
                    Mark(folder, "details: 128 processor tiles");
                    rail.ScrollDetailsToEndForCheck();
                    await Task.Delay(400);
                    var tilesLine = rail.CpuDetailsTilesForCheck();
                    summary.AppendLine(tilesLine);

                    if (!tilesLine.StartsWith("rail-details-tiles=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the processor tiles overlap, clip or cannot reach the last row");
                        failures++;
                    }

                    // The panel's own Close button is a detail control too: pressing it closes
                    // the panel and leaves a fresh dwell, without starting a cleanup.
                    Mark(folder, "details: close button");
                    var closePressed = PressButton(rail.DetailsCloseButtonForCheck);
                    await Task.Delay(400);
                    summary.AppendLine(rail.DetailsClosedForCheck());

                    if (!closePressed)
                    {
                        summary.AppendLine("problem=the details Close button could not be pressed");
                        failures++;
                    }

                    // The keyboard path: Reading details sits before Settings, replaces the
                    // action rows with the eligible readings in strip order plus Back, and
                    // selecting one moves the keyboard into the panel with focus on Close.
                    // A build machine can refuse foreground changes, so the main window is
                    // asked for the foreground first to find out whether the handoff can be
                    // proved here at all; focus is checked either way.
                    Mark(folder, "details: keyboard list");
                    window.Activate();
                    await Task.Delay(250);
                    var mainHandle = Win32Interop.GetWindowFromWindowId(window.AppWindow.Id);
                    var foregroundProvable = GetForegroundWindow() == mainHandle;
                    rail.ShowKeyboardActionsForCheck();
                    await Task.Delay(400);
                    var labels = rail.ActionLabelsForCheck();
                    var readingAt = Array.IndexOf(labels, "Reading details");
                    var settingsAt = Array.IndexOf(labels, "Settings");
                    var ordered = readingAt >= 0 && settingsAt > readingAt;
                    var chooserPressed = PressButton(rail.ActionButtonForCheck("Reading details"));
                    await Task.Delay(400);

                    var eligible = rail.SideEligibleForCheck();
                    var chooserLabels = rail.ActionLabelsForCheck();
                    var expected = new List<string>();

                    foreach (var item in eligible)
                    {
                        expected.Add(RailItemText.Name(item));
                    }

                    expected.Add("Back");
                    var namesMatch = chooserLabels.SequenceEqual(expected);

                    summary.AppendLine(
                        "rail-details-chooser=order=" + (ordered ? "yes" : "no")
                        + " names=" + (namesMatch ? "yes" : "no")
                        + " pressed=" + (chooserPressed ? "yes" : "no")
                        + " count=" + chooserLabels.Length.ToString(CultureInfo.InvariantCulture));

                    if (!ordered || !chooserPressed || !namesMatch || eligible.Length == 0)
                    {
                        summary.AppendLine("problem=the keyboard reading list was not offered correctly");
                        failures++;
                    }

                    Mark(folder, "details: keyboard choice");
                    var choice = eligible.Length > 0
                        && PressButton(rail.ActionButtonForCheck(RailItemText.Name(eligible[0])));
                    await Task.Delay(500);
                    summary.AppendLine(rail.DetailsKeyboardForCheck(foregroundProvable));

                    if (!choice)
                    {
                        summary.AppendLine("problem=the keyboard reading could not be chosen");
                        failures++;
                    }

                    var keyboardClose = PressButton(rail.DetailsCloseButtonForCheck);
                    await Task.Delay(400);

                    summary.AppendLine(
                        "rail-details-keyboard-closed=open="
                        + (rail.DetailsOpenForCheck ? "yes" : "no")
                        + " pressed=" + (keyboardClose ? "yes" : "no"));

                    if (!keyboardClose || rail.DetailsOpenForCheck)
                    {
                        summary.AppendLine("problem=the keyboard details panel did not close by its button");
                        failures++;
                    }

                    // Opening and closing the panel, including its own controls, is not the
                    // cleanup gesture and must never start one.
                    summary.AppendLine(
                        "rail-details-clean="
                        + (rail.CleanCountForCheck == cleans ? "none" : "started"));

                    if (rail.CleanCountForCheck != cleans)
                    {
                        summary.AppendLine("problem=a details control started a cleanup");
                        failures++;
                    }

                    // A narrow, short work area at 200% text must still fit the actual pop-up
                    // clients: the card never covers its source row or strip, and the larger
                    // panel narrows, stays inside the area and keeps its Close reachable.
                    Mark(folder, "fit: narrow short 200% text");
                    rail.EnterNarrowFitForCheck();
                    await Task.Delay(300);
                    rail.ShowCardForItemForCheck(RailItem.Cpu);
                    await Task.Delay(500);
                    var fitCard = rail.CardFitForCheck();
                    summary.AppendLine(fitCard);

                    if (!fitCard.StartsWith("rail-fit-card=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the side card did not fit a narrow work area at 200% text");
                        failures++;
                    }

                    rail.ShowDetailsForCheck(RailItem.Cpu, 128);
                    await Task.Delay(600);
                    var fitDetails = rail.DetailsFitForCheck();
                    summary.AppendLine(fitDetails);

                    if (!fitDetails.StartsWith("rail-fit-details=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the details panel did not fit a narrow short work area at 200% text");
                        failures++;
                    }

                    // Too narrow for either pop-up beside the strip at 200% text: the hover card
                    // is skipped rather than re-shown over its source row, and the explicit
                    // Details and Actions panels fall back to the whole work area with scrolling.
                    Mark(folder, "fit: tiny 200% text skip and fallback");
                    rail.EnterTinyFitForCheck();
                    await Task.Delay(300);
                    rail.ShowCardForItemForCheck(RailItem.Cpu);
                    await Task.Delay(500);
                    var skippedCard = rail.CardSkippedForCheck(RailItem.Cpu);
                    summary.AppendLine(skippedCard);

                    if (!skippedCard.StartsWith("rail-fit-card-skip=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the side card was shown when it could not fit its work area");
                        failures++;
                    }

                    rail.ShowDetailsForCheck(RailItem.Cpu, 128);
                    await Task.Delay(600);
                    var fallbackDetails = rail.DetailsFallbackForCheck();
                    summary.AppendLine(fallbackDetails);

                    if (!fallbackDetails.StartsWith("rail-fit-details-fallback=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the details panel did not fall back to the whole tiny work area");
                        failures++;
                    }

                    rail.ShowKeyboardActionsForCheck();
                    await Task.Delay(500);
                    rail.ScrollActionsToEndForCheck();
                    await Task.Delay(400);
                    var fallbackActions = rail.ActionsFallbackForCheck();
                    summary.AppendLine(fallbackActions);

                    if (!fallbackActions.StartsWith("rail-fit-actions=ok", StringComparison.Ordinal))
                    {
                        summary.AppendLine("problem=the actions panel did not fall back to the whole tiny work area");
                        failures++;
                    }

                    rail.ExitNarrowFitForCheck();
                    await Task.Delay(300);
                }

                Mark(folder, "dark: apply theme");
                rail.ApplyTheme(AppTheme.Dark);
                Mark(folder, "dark: open card");
                rail.ShowCardForCheck(0);
                await Task.Delay(700);

                Mark(folder, "dark: capture");
                var dark = await CaptureAsync(rail.CardHandle, Path.Combine(folder, RailDarkImageName));

                summary.AppendLine(
                    "rail-dark=on"
                    + " width=" + dark.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + dark.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + dark.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + dark.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + dark.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + dark.Bytes.ToString(CultureInfo.InvariantCulture));

                // A dark rail on a light desktop was the reported fault: a white panel beside
                // the black strip. The window's own dark share is what tells a properly dark
                // rail from that one, and the threshold sits well below what a dark rail
                // measures and well above what the light panel measured.
                if (dark.Dark < 35)
                {
                    summary.AppendLine(
                        "problem=rail-dark only " + dark.Dark.ToString(CultureInfo.InvariantCulture)
                        + "% of the window is dark, so the rail did not follow the dark theme");
                    failures++;
                }

                rail.ApplyTheme(theme);
                rail.CollapseForCheck();
                await Task.Delay(300);

                // Two more pictures, and neither is a gate. The desktop says whether the rail
                // is on screen at all, and the window asked to draw itself says whether its
                // content is painted even when the compositor keeps it out of a screen copy.
                // Between them they say which half of the pipeline is short a picture.
                var desktop = await CaptureDesktopAsync(folder);

                summary.AppendLine(
                    "desktop=on"
                    + " width=" + desktop.Width.ToString(CultureInfo.InvariantCulture)
                    + " height=" + desktop.Height.ToString(CultureInfo.InvariantCulture)
                    + " colours=" + desktop.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + desktop.Dark.ToString(CultureInfo.InvariantCulture));

                var drawn = await CaptureAsync(
                    rail.Handle,
                    Path.Combine(folder, RailDrawnImageName),
                    windowRendering: true);

                summary.AppendLine(
                    "rail-drawn=on"
                    + " colours=" + drawn.Colours.ToString(CultureInfo.InvariantCulture)
                    + " dark=" + drawn.Dark.ToString(CultureInfo.InvariantCulture)
                    + " vivid=" + drawn.Vivid.ToString(CultureInfo.InvariantCulture)
                    + " bytes=" + drawn.Bytes.ToString(CultureInfo.InvariantCulture));

                // Selecting Settings from the rail's own actions opens the main window on its
                // Settings page, in the rail's category. The window is hidden first and the
                // page is moved to General so the verdict says the rail's command did both.
                Mark(folder, "rail: settings action");
                var railSettingsPage = (navigation.Content as Frame)?.Content as SettingsPage;
                railSettingsPage?.ShowGeneralForCheck();
                await Task.Delay(200);
                var onGeneral = railSettingsPage is not null && !railSettingsPage.ShowsRailCategory;
                window.AppWindow.Hide();
                await Task.Delay(300);
                var hiddenForSettings = !window.AppWindow.IsVisible;
                rail.ShowKeyboardActionsForCheck();
                await Task.Delay(400);
                var settingsPressed = PressButton(rail.ActionButtonForCheck("Settings"));
                await Task.Delay(700);
                var mainShown = window.AppWindow.IsVisible;
                var onSettings = navigation.SelectedItem is NavigationViewItem { Tag: "settings" };
                var onRailCategory = railSettingsPage?.ShowsRailCategory == true;

                summary.AppendLine(
                    "rail-settings=open=" + (mainShown ? "yes" : "no")
                    + " hidden=" + (hiddenForSettings ? "yes" : "no")
                    + " page=" + (onSettings ? "yes" : "no")
                    + " general=" + (onGeneral ? "yes" : "no")
                    + " category=" + (onRailCategory ? "yes" : "no")
                    + " pressed=" + (settingsPressed ? "yes" : "no"));

                if (!hiddenForSettings || !settingsPressed || !mainShown || !onSettings || !onGeneral || !onRailCategory)
                {
                    summary.AppendLine("problem=selecting Settings from the rail did not open the main window on the rail's category");
                    failures++;
                }

                // A slow or stopped sampler can still have one publication queued when Exit
                // disposes the rail. Disposal must stop every timer, clear the history and let
                // the queued callback drop itself without drawing.
                Mark(folder, "rail: exit drain");
                var historyBeforeExit = rail.HistoryCountForCheck;
                var updatesBeforeExit = rail.UpdatesForCheck;
                var queuedBeforeExit = rail.QueueUpdateAndDisposeForCheck();
                await Task.Delay(400);
                var updatesAfterExit = rail.UpdatesForCheck;
                var clearedHistory = rail.HistoryCountForCheck;
                var timersStopped = !rail.TimersRunningForCheck;

                summary.AppendLine(
                    "rail-exit=queued=" + (queuedBeforeExit ? "yes" : "no")
                    + " rendered=" + (updatesAfterExit == updatesBeforeExit ? "no" : "yes")
                    + " before=" + historyBeforeExit.ToString(CultureInfo.InvariantCulture)
                    + " history=" + clearedHistory.ToString(CultureInfo.InvariantCulture)
                    + " timers=" + (timersStopped ? "stopped" : "running"));

                if (!queuedBeforeExit
                    || updatesAfterExit != updatesBeforeExit
                    || historyBeforeExit <= 0
                    || clearedHistory != 0
                    || !timersStopped)
                {
                    summary.AppendLine("problem=queued work ran or a timer stayed alive after disposal");
                    failures++;
                }
            }
            catch (Exception exception) when (exception is not OutOfMemoryException)
            {
                summary.AppendLine("problem=rail " + exception.GetType().Name + ": " + exception.Message);
                failures++;
            }
        }
        else
        {
            summary.AppendLine("rail=off");
        }

        summary.AppendLine("result=" + (failures == 0 ? "ok" : failures + " page(s) failed"));

        await File.WriteAllTextAsync(Path.Combine(folder, SummaryFileName), summary.ToString());

        return failures == 0 ? 0 : 2;
    }

    /// <summary>
    /// Waits until the named page is the one in the frame, loaded and given a size.
    /// </summary>
    /// <remarks>
    /// Capturing a page that has not been measured produces an image of the window with
    /// nothing in it, and capturing one that is still arriving produces the animation. Both
    /// are caught here rather than turned into an image that has to be interpreted.
    /// </remarks>
    private static async Task WaitForPageAsync(NavigationView navigation, Type pageType)
    {
        var deadline = DateTime.UtcNow + PageTimeout;

        while (DateTime.UtcNow < deadline)
        {
            if (navigation.Content is Frame frame
                && frame.CurrentSourcePageType == pageType
                && frame.Content is FrameworkElement page
                && page.IsLoaded
                && page.ActualWidth > 0
                && page.ActualHeight > 0)
            {
                // A page that reads the machine when it opens has not drawn its answer yet. The
                // Settings page asks Task Scheduler whether this program starts at sign-in, and
                // writes the answer back when the settings file disagrees, so waiting here is
                // also what makes the write part of a run rather than something a fast exit can
                // cut off. A page that never finishes is a failure, not a longer wait.
                if (page is ISettlingPage settling)
                {
                    await settling.Settled.WaitAsync(PageTimeout);
                }

                // The entrance transition is still running at this point. A short settle is
                // what makes the picture the page rather than the movement into it.
                await Task.Delay(600);
                return;
            }

            await Task.Delay(100);
        }

        throw new TimeoutException(pageType.Name + " did not appear in the window.");
    }

    /// <summary>Presses a button through its own automation peer, for the self-check.</summary>
    /// <param name="button">The button to press, or null when it is not there.</param>
    /// <returns>True when the button existed and its invoke pattern ran.</returns>
    private static bool PressButton(Button? button)
    {
        if (button is null)
        {
            return false;
        }

        var peer = new ButtonAutomationPeer(button);

        if (peer.GetPattern(PatternInterface.Invoke) is not IInvokeProvider invoke)
        {
            return false;
        }

        invoke.Invoke();

        return true;
    }

    /// <summary>Copies the window's area of the screen to a PNG and reports what it contains.</summary>
    private static Task<Rendered> CaptureAsync(Window window, string path) =>
        CaptureAsync(Win32Interop.GetWindowFromWindowId(window.AppWindow.Id), path);

    /// <summary>Copies a window's area of the screen to a PNG and reports what it contains.</summary>
    /// <param name="handle">The native handle of the window to copy.</param>
    /// <param name="path">Where the PNG is written.</param>
    /// <param name="windowRendering">
    /// Whether to ask the window to draw itself rather than copy the screen where it sits.
    /// </param>
    /// <returns>What the image measured.</returns>
    private static async Task<Rendered> CaptureAsync(nint handle, string path, bool windowRendering = false)
    {
        if (handle == 0)
        {
            throw new InvalidOperationException("The window has no handle to capture.");
        }

        var bounds = VisibleBounds(handle);
        var width = bounds.Right - bounds.Left;
        var height = bounds.Bottom - bounds.Top;

        if (width <= 0 || height <= 0)
        {
            throw new InvalidOperationException("The window has no area on screen.");
        }

        var pixels = ReadScreen(
            bounds.Left,
            bounds.Top,
            width,
            height,
            windowRendering ? handle : 0);
        var bytes = await EncodePngAsync(width, height, pixels);

        await File.WriteAllBytesAsync(path, bytes);

        return new Rendered(
            width,
            height,
            CountColours(pixels),
            CountDark(pixels),
            CountVivid(pixels),
            bytes.LongLength,
            bounds.Left,
            bounds.Top,
            MatchBackground(pixels, width, height, bounds.Left, bounds.Top));
    }

    private static byte[]? _background;
    private static int _backgroundWidth;
    private static int _backgroundHeight;

    /// <summary>Remembers what is on screen where the rail is, before a panel opens over it.</summary>
    /// <remarks>
    /// Taken while the rail is collapsed. The area a card or the sheet will later cover is still
    /// the desktop in this picture, so a later capture of the same rectangle can be told apart:
    /// a panel that leaves the desktop showing through reads as a high share of this picture,
    /// and an opaque one does not. It is evidence for whoever reads the summary, not a gate.
    /// </remarks>
    private static void CaptureBackground()
    {
        _backgroundWidth = GetSystemMetrics(SmCxScreen);
        _backgroundHeight = GetSystemMetrics(SmCyScreen);

        if (_backgroundWidth <= 0 || _backgroundHeight <= 0)
        {
            _background = null;
            return;
        }

        _background = ReadScreen(0, 0, _backgroundWidth, _backgroundHeight);
    }

    /// <summary>How much of a captured rectangle still shows the background behind it.</summary>
    /// <param name="pixels">The captured rectangle, top-down.</param>
    /// <param name="width">Its width in pixels.</param>
    /// <param name="height">Its height in pixels.</param>
    /// <param name="left">Its left edge in screen coordinates.</param>
    /// <param name="top">Its top edge in screen coordinates.</param>
    /// <returns>The share that matches, 0 to 100, or -1 when there is no reference.</returns>
    private static int MatchBackground(byte[] pixels, int width, int height, int left, int top)
    {
        var background = _background;

        if (background is null)
        {
            return -1;
        }

        var sampled = 0;
        var matched = 0;

        for (var y = 0; y < height; y++)
        {
            var screenY = top + y;

            if (screenY < 0 || screenY >= _backgroundHeight)
            {
                continue;
            }

            for (var x = 0; x < width; x++)
            {
                var screenX = left + x;

                if (screenX < 0 || screenX >= _backgroundWidth)
                {
                    continue;
                }

                // Both buffers are the same channel order, so the comparison does not care
                // which it is. The alpha byte is ignored: a screen copy is opaque.
                var p = ((y * width) + x) * 4;
                var b = ((screenY * _backgroundWidth) + screenX) * 4;

                if (Math.Abs(pixels[p] - background[b]) <= 4
                    && Math.Abs(pixels[p + 1] - background[b + 1]) <= 4
                    && Math.Abs(pixels[p + 2] - background[b + 2]) <= 4)
                {
                    matched++;
                }

                sampled++;
            }
        }

        return sampled == 0
            ? 0
            : (int)Math.Round(matched * 100.0 / sampled, MidpointRounding.AwayFromZero);
    }

    /// <summary>
    /// The rectangle the window is actually drawn in, in screen coordinates.
    /// </summary>
    /// <remarks>
    /// <see cref="GetWindowRect"/> includes the invisible border a resizable window carries
    /// for hit-testing, so a picture taken from it has a strip of whatever is behind the
    /// window along its right and bottom edges. The window manager reports the visible frame
    /// separately, and that is the rectangle worth copying. The fallback is for a window the
    /// window manager does not know about, which should not happen and must not stop the
    /// capture.
    /// </remarks>
    private static NativeRect VisibleBounds(nint handle)
    {
        if (DwmGetWindowAttribute(
                handle,
                DwmExtendedFrameBounds,
                out var bounds,
                (uint)Marshal.SizeOf<NativeRect>()) == 0)
        {
            return bounds;
        }

        if (GetWindowRect(handle, out var rect))
        {
            return rect;
        }

        throw new InvalidOperationException(
            "The window's position could not be read: "
            + Marshal.GetLastWin32Error().ToString(CultureInfo.InvariantCulture));
    }

    /// <summary>
    /// Pictures the whole desktop, so a rail that is not on screen is told apart from one that
    /// draws nothing.
    /// </summary>
    /// <param name="folder">Where the PNG is written.</param>
    /// <returns>What the image measured.</returns>
    private static async Task<Rendered> CaptureDesktopAsync(string folder)
    {
        var width = GetSystemMetrics(SmCxScreen);
        var height = GetSystemMetrics(SmCyScreen);

        if (width <= 0 || height <= 0)
        {
            throw new InvalidOperationException("The screen has no size to copy.");
        }

        var pixels = ReadScreen(0, 0, width, height);
        var bytes = await EncodePngAsync(width, height, pixels);

        await File.WriteAllBytesAsync(Path.Combine(folder, DesktopImageName), bytes);

        return new Rendered(width, height, CountColours(pixels), CountDark(pixels), CountVivid(pixels), bytes.LongLength, 0, 0, -1);
    }

    /// <summary>Copies a rectangle of the screen into a top-down BGRA buffer.</summary>
    /// <param name="left">Left edge of the rectangle in screen coordinates.</param>
    /// <param name="top">Top edge of the rectangle in screen coordinates.</param>
    /// <param name="width">Width of the rectangle.</param>
    /// <param name="height">Height of the rectangle.</param>
    /// <param name="window">
    /// When non-zero, asks that window to render itself into the buffer instead of copying the
    /// screen. A window that the compositor draws on its own surface is not always in a copy
    /// taken from the screen, and this is how the picture gets at what the window itself draws.
    /// </param>
    private static byte[] ReadScreen(int left, int top, int width, int height, nint window = 0)
    {
        var screen = GetDC(0);

        if (screen == 0)
        {
            throw new InvalidOperationException("The screen could not be read.");
        }

        var memory = CreateCompatibleDC(screen);
        var bitmap = memory == 0 ? 0 : CreateCompatibleBitmap(screen, width, height);
        var previous = bitmap == 0 ? 0 : SelectObject(memory, bitmap);
        var size = checked(width * height * 4);
        var buffer = Marshal.AllocHGlobal(size);

        try
        {
            if (memory == 0 || bitmap == 0 || previous == 0)
            {
                throw new InvalidOperationException("A copy of the screen could not be prepared.");
            }

            var copied = window != 0
                ? PrintWindow(window, memory, PrintWindowFullContent)
                : BitBlt(
                    memory,
                    0,
                    0,
                    width,
                    height,
                    screen,
                    left,
                    top,
                    BitBltSourceCopy | BitBltCaptureBlt);

            if (!copied)
            {
                throw new InvalidOperationException(
                    "The picture could not be copied: "
                    + Marshal.GetLastWin32Error().ToString(CultureInfo.InvariantCulture));
            }

            var info = new BitmapInfo
            {
                Header = new BitmapInfoHeader
                {
                    Size = (uint)Marshal.SizeOf<BitmapInfoHeader>(),
                    Width = width,
                    // A negative height asks for the rows top down, which is the order the
                    // PNG encoder expects.
                    Height = -height,
                    Planes = 1,
                    BitCount = 32,
                    Compression = 0,
                },
            };

            if (GetDIBits(memory, bitmap, 0, (uint)height, buffer, ref info, DibRgbColours) == 0)
            {
                throw new InvalidOperationException("The copied pixels could not be read.");
            }

            var pixels = new byte[size];
            Marshal.Copy(buffer, pixels, 0, size);

            // A screen copy carries no transparency, and the colour channel of every pixel is
            // already opaque. Writing the alpha channel keeps the image from encoding as one
            // that a viewer shows as blank.
            for (var offset = 3; offset < pixels.Length; offset += 4)
            {
                pixels[offset] = byte.MaxValue;
            }

            return pixels;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);

            if (previous != 0)
            {
                _ = SelectObject(memory, previous);
            }

            if (bitmap != 0)
            {
                _ = DeleteObject(bitmap);
            }

            if (memory != 0)
            {
                _ = DeleteDC(memory);
            }

            _ = ReleaseDC(0, screen);
        }
    }

    /// <summary>Encodes raw BGRA pixels as a PNG and returns the file's bytes.</summary>
    private static async Task<byte[]> EncodePngAsync(int width, int height, byte[] pixels)
    {
        using var stream = new InMemoryRandomAccessStream();

        var encoder = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, stream);
        encoder.SetPixelData(
            BitmapPixelFormat.Bgra8,
            BitmapAlphaMode.Premultiplied,
            (uint)width,
            (uint)height,
            96,
            96,
            pixels);
        await encoder.FlushAsync();

        var size = checked((int)stream.Size);
        var bytes = new byte[size];

        using (var reader = new DataReader(stream.GetInputStreamAt(0)))
        {
            await reader.LoadAsync((uint)size);
            reader.ReadBytes(bytes);
        }

        return bytes;
    }

    /// <summary>Counts distinct colours in a sample of the pixels.</summary>
    /// <remarks>
    /// Every sixteenth pixel is enough to tell a page from a blank rectangle, and the count
    /// stops early so a photograph-like image cannot cost anything.
    /// </remarks>
    private static int CountColours(byte[] pixels)
    {
        var seen = new HashSet<uint>();

        for (var offset = 0; offset + 3 < pixels.Length; offset += 4 * 16)
        {
            var colour = (uint)(pixels[offset]
                | (pixels[offset + 1] << 8)
                | (pixels[offset + 2] << 16)
                | (pixels[offset + 3] << 24));

            _ = seen.Add(colour);

            if (seen.Count >= ColourCap)
            {
                break;
            }
        }

        return seen.Count;
    }

    /// <summary>The share of sampled pixels that are dark, as a percentage.</summary>
    /// <remarks>
    /// The rail draws on a near-black surface. A window that has shown its frame but not its
    /// content is a light rectangle, and that is the failure this measures: the colour count
    /// alone cannot tell a blank window from a drawn one, because a border and a background
    /// are already two colours. This is only asked of the rail; a page is judged by its
    /// colours.
    /// </remarks>
    private static int CountDark(byte[] pixels)
    {
        var sampled = 0;
        var dark = 0;

        for (var offset = 0; offset + 3 < pixels.Length; offset += 4 * 16)
        {
            sampled++;

            var luminance = (0.299 * pixels[offset + 2])
                + (0.587 * pixels[offset + 1])
                + (0.114 * pixels[offset]);

            if (luminance < 60)
            {
                dark++;
            }
        }

        return sampled == 0 ? 0 : (int)Math.Round(dark * 100.0 / sampled, MidpointRounding.AwayFromZero);
    }

    /// <summary>The share of sampled pixels that carry a colour rather than a shade.</summary>
    /// <remarks>
    /// Every gauge's arc is drawn in a colour of its own, and nothing else on the rail is
    /// saturated: the surface, the value and the name are shades of the theme. This is
    /// reported beside the picture so a reader can see that rings were drawn; it is not a
    /// gate, because the rail follows the theme and a low reading can leave very little
    /// coloured ink in a single frame.
    /// </remarks>
    private static int CountVivid(byte[] pixels)
    {
        var sampled = 0;
        var vivid = 0;

        for (var offset = 0; offset + 3 < pixels.Length; offset += 4 * 16)
        {
            sampled++;

            var blue = pixels[offset];
            var green = pixels[offset + 1];
            var red = pixels[offset + 2];
            var spread = Math.Max(red, Math.Max(green, blue)) - Math.Min(red, Math.Min(green, blue));

            if (spread >= 48)
            {
                vivid++;
            }
        }

        return sampled == 0 ? 0 : (int)Math.Round(vivid * 100.0 / sampled, MidpointRounding.AwayFromZero);
    }

    /// <summary>Checks the colour rule the rail paints with, without a window.</summary>
    /// <returns>The line to report, and how many checks failed.</returns>
    /// <remarks>
    /// The gate is the arithmetic, not a picture: a colour that is unreadable on one theme is
    /// still a colour, and looks fine in a single capture. Black, white and a colour that
    /// matches the panel are the three cases that are hardest to tell apart by eye, so they
    /// are resolved against both opaque themes here, and high contrast is checked to paint
    /// nothing at all rather than a saved colour the system would overrule.
    /// </remarks>
    private static (string Line, int Failures) CheckRailColours()
    {
        var failures = 0;
        var checks = 0;

        var light = new RailColor(0xF3, 0xF3, 0xF3);
        var dark = new RailColor(0x20, 0x20, 0x20);
        var lightCard = new RailColor(0xFB, 0xFB, 0xFB);
        var darkCard = new RailColor(0x2C, 0x2C, 0x2C);
        var lightInk = new RailColor(0x1A, 0x1A, 0x1A);
        var darkInk = new RailColor(0xF0, 0xF0, 0xF0);

        var black = new RailColor(0x00, 0x00, 0x00);
        var white = new RailColor(0xFF, 0xFF, 0xFF);
        var blue = new RailColor(0x3B, 0x82, 0xF6);

        foreach (var (surface, card, ink) in new[]
        {
            (light, lightCard, lightInk),
            (dark, darkCard, darkInk),
        })
        {
            var matching = new RailColor(surface.Red, surface.Green, surface.Blue);

            var appearance = new RailAppearanceSettings { Preset = RailColorPreset.Distinct }
                .WithColor(RailItem.Cpu, black)
                .WithColor(RailItem.Gpu, white)
                .WithColor(RailItem.Memory, matching)
                .WithColor(RailItem.Disk, blue);

            var palette = RailPalette.Resolve(
                appearance,
                RailPalette.ToWindows(surface),
                RailPalette.ToWindows(card),
                RailPalette.ToWindows(ink),
                RailPalette.ToWindows(blue),
                highContrast: false);

            foreach (var item in RailCompactSettings.Default.Order)
            {
                checks += 2;
                failures += CheckAccent(palette.Strip(item), surface);
                failures += CheckAccent(palette.Card(item), card);
            }

            var windows = RailPalette.Resolve(
                RailAppearanceSettings.Default,
                RailPalette.ToWindows(surface),
                RailPalette.ToWindows(card),
                RailPalette.ToWindows(ink),
                RailPalette.ToWindows(blue),
                highContrast: false);

            checks++;
            failures += CheckAccent(windows.NeutralSeries, surface);
        }

        var contrasted = RailPalette.Resolve(
            new RailAppearanceSettings { Preset = RailColorPreset.Distinct },
            RailPalette.ToWindows(light),
            RailPalette.ToWindows(lightCard),
            RailPalette.ToWindows(lightInk),
            RailPalette.ToWindows(blue),
            highContrast: true);

        checks++;

        if (!contrasted.HighContrast || contrasted.Strip(RailItem.Cpu) is not null)
        {
            failures++;
        }

        int CheckAccent(Windows.UI.Color? color, RailColor background) =>
            color is { } painted
                && RailColor.Contrast(RailPalette.FromWindows(painted), background)
                    >= RailColor.StrokeContrastFloor
                ? 0
                : 1;

        return failures == 0
            ? (
                "rail-colours=ok checks=" + checks.ToString(CultureInfo.InvariantCulture)
                + " floor=" + RailColor.StrokeContrastFloor.ToString("0.0", CultureInfo.InvariantCulture)
                + " high-contrast=none",
                failures)
            : ("problem=rail-colours " + failures.ToString(CultureInfo.InvariantCulture)
                + " of " + checks.ToString(CultureInfo.InvariantCulture)
                + " resolved colours missed the contrast floor", failures);
    }

    /// <summary>What one captured page measured.</summary>
    private readonly record struct Rendered(
        int Width,
        int Height,
        int Colours,
        int Dark,
        int Vivid,
        long Bytes,
        int Left,
        int Top,
        int Match);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRect
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BitmapInfoHeader
    {
        public uint Size;
        public int Width;
        public int Height;
        public ushort Planes;
        public ushort BitCount;
        public uint Compression;
        public uint SizeImage;
        public int XPelsPerMeter;
        public int YPelsPerMeter;
        public uint ColoursUsed;
        public uint ColoursImportant;
    }

    /// <summary>The header plus one palette entry, which is the shape the call expects.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct BitmapInfo
    {
        public BitmapInfoHeader Header;
        public uint Colours;
    }

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetWindowRect(nint window, out NativeRect bounds);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    [LibraryImport("dwmapi.dll", SetLastError = true)]
    private static partial int DwmGetWindowAttribute(nint window, uint attribute, out NativeRect value, uint size);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint GetDC(nint window);

    [LibraryImport("user32.dll")]
    private static partial int ReleaseDC(nint window, nint deviceContext);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    private static partial nint CreateCompatibleDC(nint deviceContext);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    private static partial nint CreateCompatibleBitmap(nint deviceContext, int width, int height);

    [LibraryImport("gdi32.dll")]
    private static partial nint SelectObject(nint deviceContext, nint objectHandle);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool BitBlt(
        nint destination,
        int x,
        int y,
        int width,
        int height,
        nint source,
        int sourceX,
        int sourceY,
        uint operation);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    private static partial int GetDIBits(
        nint deviceContext,
        nint bitmap,
        uint startLine,
        uint lineCount,
        nint bits,
        ref BitmapInfo info,
        uint usage);

    [LibraryImport("gdi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeleteObject(nint objectHandle);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PrintWindow(nint window, nint deviceContext, uint flags);

    [LibraryImport("user32.dll")]
    private static partial int GetSystemMetrics(int index);

    [LibraryImport("gdi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeleteDC(nint deviceContext);
}
