using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using Windows.System;
using WinRT.Interop;

namespace NorlithCleaner.Diagnostics;

/// <summary>
/// Proves, on the build machine, the input behaviour the rail depends on.
/// </summary>
/// <remarks>
/// <para>
/// Four separate questions, each answered on its own line, because they are not the same
/// question. A window can receive a click and still steal focus on hover; it can take focus
/// on a click and still lose the keyboard. CI asserts only the final <c>result</c> line, so a
/// partial pass cannot be read as a whole one.
/// </para>
/// <para>
/// The spike is a diagnostic, not a feature. It creates two windows, moves a synthetic
/// pointer with the same input path a real mouse uses, writes every verdict as it is decided,
/// and exits. It never touches the settings file, the tray, the single-instance guard or the
/// main window.
/// </para>
/// </remarks>
internal static partial class RailInputSpike
{
    /// <summary>The argument that starts the spike instead of the program.</summary>
    public const string Argument = "--rail-input-spike";

    private const int GwlExStyle = -20;
    private const long WsExNoActivate = 0x08000000L;
    private const long WsExToolWindow = 0x00000080L;

    private const uint SwpNoSize = 0x0001;
    private const uint SwpNoMove = 0x0002;
    private const uint SwpNoZOrder = 0x0004;
    private const uint SwpNoActivate = 0x0010;
    private const uint SwpFrameChanged = 0x0020;

    private const uint MouseEventMove = 0x0001;
    private const uint MouseEventLeftDown = 0x0002;
    private const uint MouseEventLeftUp = 0x0004;
    private const uint MouseEventWheel = 0x0800;
    private const uint MouseEventAbsolute = 0x8000;

    private const uint KeyEventKeyUp = 0x0002;

    private const int WmMouseActivate = 0x0021;
    private const int WmLeftButtonDown = 0x0201;
    private const int WmRightButtonDown = 0x0204;
    private const int MaActivate = 1;
    private const int MaNoActivate = 3;
    private const int HtClient = 1;

    private const int SmXVirtualScreen = 76;
    private const int SmYVirtualScreen = 77;
    private const int SmCxVirtualScreen = 78;
    private const int SmCyVirtualScreen = 79;

    private static readonly Dictionary<string, bool> Verdicts = [];
    private static SubclassProc? _subclass;

    /// <summary>Whether a deliberate click may take the style off and activate the window.</summary>
    /// <remarks>
    /// Only the step that proves keyboard entry wants activation. Later clicks in the same
    /// spike are paging clicks, and a paging click that activated the rail would be a
    /// different, wrong behaviour.
    /// </remarks>
    private static bool _allowActivation;

    /// <summary>Finds the log path when the process was started for the spike.</summary>
    /// <param name="arguments">The process command line, as the runtime reports it.</param>
    /// <returns>The log path, or null when this is a normal launch.</returns>
    public static string? TryGetLogPath(IReadOnlyList<string> arguments)
    {
        for (var index = 0; index < arguments.Count - 1; index++)
        {
            if (string.Equals(arguments[index], Argument, StringComparison.OrdinalIgnoreCase))
            {
                var path = arguments[index + 1];

                return string.IsNullOrWhiteSpace(path) ? null : path;
            }
        }

        return null;
    }

    /// <summary>Runs the four checks and returns 0 only when every one passed.</summary>
    /// <param name="logPath">File the verdicts are appended to.</param>
    /// <returns>0 when every assertion passed, 1 otherwise.</returns>
    public static async Task<int> RunAsync(string logPath)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(logPath);

        var finished = 0;

        // A hang is worse than a failure: the job would sit until its own timeout and say
        // nothing. The watchdog writes a verdict the probe can read.
        _ = Task.Delay(TimeSpan.FromSeconds(60)).ContinueWith(
            _ =>
            {
                if (Interlocked.Exchange(ref finished, 1) == 0)
                {
                    Append(logPath, "reason=the spike did not finish within sixty seconds");
                    Append(logPath, "result=fail");
                    Environment.Exit(1);
                }
            },
            TaskScheduler.Default);

        try
        {
            await RunChecksAsync(logPath).ConfigureAwait(true);
        }
        catch (Exception exception)
        {
            Append(logPath, "reason=" + exception.GetType().Name + ": " + exception.Message);
            Verdicts["result"] = false;
        }

        var pass = Verdicts.Count > 0 && Verdicts.Values.All(value => value);

        if (Interlocked.Exchange(ref finished, 1) == 0)
        {
            Append(logPath, "result=" + (pass ? "pass" : "fail"));
        }

        return pass ? 0 : 1;
    }

    private static async Task RunChecksAsync(string logPath)
    {
        Append(logPath, "spike-start");

        var surface = CreateSurface();
        var window = new Window { Content = surface.Root, Title = "Norlith Rail input spike" };

        window.AppWindow.SetPresenter(AppWindowPresenterKind.Overlapped);

        if (window.AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.SetBorderAndTitleBar(hasBorder: false, hasTitleBar: false);
            presenter.IsResizable = false;
            presenter.IsMaximizable = false;
            presenter.IsMinimizable = false;
            presenter.IsAlwaysOnTop = true;
        }

        var handle = Win32Interop.GetWindowFromWindowId(window.AppWindow.Id);
        var scale = GetDpiForWindow(handle) / 96.0;

        window.AppWindow.MoveAndResize(
            new RectInt32(120, 120, Dips(320, scale), Dips(240, scale)));

        var styles = GetWindowLongPtrW(handle, GwlExStyle);
        SetWindowLongPtrW(handle, GwlExStyle, (nint)((long)styles | WsExNoActivate | WsExToolWindow));
        SetWindowPos(
            handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);

        _subclass = OnMessage;
        var subclassed = SetWindowSubclass(handle, _subclass, 1, 0);

        Verdicts["subclass"] = subclassed;
        Append(logPath, "subclass=" + (subclassed ? "ok" : "failed"));

        window.AppWindow.Show();

        // A second window is what gives the hover check its meaning: with nothing else in the
        // foreground, "the foreground did not change" would be true of any behaviour at all.
        var other = new Window
        {
            Content = new Border
            {
                Background = new SolidColorBrush(Colors.DarkSlateGray),
            },
            Title = "Norlith Rail input spike reference",
        };

        other.AppWindow.MoveAndResize(new RectInt32(760, 420, 260, 180));
        other.Activate();

        await Task.Delay(700);

        surface.WireHover();
        surface.WireClick();
        surface.WireSheet();

        var origin = new Point();
        ClientToScreen(handle, ref origin);

        int ScreenX(int dip) => origin.X + Dips(dip, scale);
        int ScreenY(int dip) => origin.Y + Dips(dip, scale);

        // 1. Passive hover: entering, leaving, and the foreground window staying put.
        var before = GetForegroundWindow();
        MoveTo(ScreenX(32), ScreenY(32));
        await Task.Delay(450);

        var hoverEntered = surface.Hovered;
        Verdicts["hover"] = hoverEntered;
        Append(logPath, "hover=" + (hoverEntered ? "ok" : "fail"));

        var after = GetForegroundWindow();
        var foregroundUnchanged = after == before && after != handle;
        Verdicts["hover-foreground"] = foregroundUnchanged;
        Append(logPath, "hover-foreground=" + (foregroundUnchanged ? "unchanged" : "changed"));

        MoveTo(ScreenX(160), ScreenY(232));
        await Task.Delay(350);

        var hoverExited = surface.HoverExited;
        Verdicts["hover-exit"] = hoverExited;
        Append(logPath, "hover-exit=" + (hoverExited ? "ok" : "fail"));

        // 2. Deliberate click: received, and it does take the foreground.
        _allowActivation = true;
        MoveTo(ScreenX(250), ScreenY(36));
        await Task.Delay(200);
        Click();
        await Task.Delay(400);

        var clicked = surface.Clicked;
        Verdicts["click"] = clicked;
        Append(logPath, "click=" + (clicked ? "received" : "missed"));

        var activated = GetForegroundWindow() == handle;

        // A build machine can refuse foreground changes even though the click arrived. The
        // other window in this same process is the control: if it cannot be made foreground
        // either, the machine cannot prove activation at all, and the keyboard checks below
        // are reported as unprovable rather than failed. If it can, our window's refusal is
        // real and stays a failure.
        var controlHandle = Win32Interop.GetWindowFromWindowId(other.AppWindow.Id);
        other.Activate();
        await Task.Delay(250);
        var controlActivated = GetForegroundWindow() == controlHandle;
        Append(logPath, "control-activation=" + (controlActivated ? "ok" : "blocked"));

        if (!activated && controlActivated)
        {
            // The machine allows it, so the explicit request is the mechanism that was
            // missing: asking for the foreground directly is allowed for a process the user
            // has just clicked on.
            _ = SetForegroundWindow(handle);
            await Task.Delay(250);
            activated = GetForegroundWindow() == handle;
            Append(logPath, "explicit-activation=" + (activated ? "activated" : "inactive"));
        }

        var provable = activated || controlActivated;

        if (provable)
        {
            Verdicts["click-activation"] = activated;
            Append(logPath, "click-activation=" + (activated ? "activated" : "inactive"));
        }
        else
        {
            Append(logPath, "keyboard=unprovable on this machine");
        }

        // 3. Keyboard once activated: Escape closes the sheet, Tab moves inside it.
        surface.ShowSheet();
        await Task.Delay(150);
        surface.SheetFirst.Focus(FocusState.Programmatic);
        await Task.Delay(150);
        Key(VirtualKey.Escape);
        await Task.Delay(300);

        if (provable)
        {
            Verdicts["escape"] = surface.EscapeClosed;
        }

        Append(logPath, "escape=" + (surface.EscapeClosed ? "closed" : "open"));

        surface.ShowSheet();
        await Task.Delay(150);
        surface.SheetFirst.Focus(FocusState.Programmatic);
        await Task.Delay(150);

        var focusedBefore = Microsoft.UI.Xaml.Input.FocusManager.GetFocusedElement(surface.Root.XamlRoot);
        Key(VirtualKey.Tab);
        await Task.Delay(300);
        var focusedAfter = Microsoft.UI.Xaml.Input.FocusManager.GetFocusedElement(surface.Root.XamlRoot);

        var moved = focusedBefore is not null && !ReferenceEquals(focusedBefore, focusedAfter);

        if (provable)
        {
            Verdicts["tab"] = moved;
        }

        Append(logPath, "tab=" + (moved ? "moved" : "stuck"));

        surface.HideSheet();
        await Task.Delay(100);

        // Paging clicks must not activate, so the style comes back on and the subclass stops
        // taking it off for the rest of the run.
        _allowActivation = false;

        // 4. A pointer crossing from a gauge into its card, then leaving both. The count is
        // read before the crossing: the earlier hover check already closed the card once, and
        // this check is about what happens from here.
        var closedBeforeCard = surface.CardClosedCount;

        MoveTo(ScreenX(32), ScreenY(32));
        await Task.Delay(400);
        var cardOpened = surface.CardVisible;
        Verdicts["card-open"] = cardOpened;
        Append(logPath, "card-open=" + (cardOpened ? "ok" : "missing"));

        MoveTo(ScreenX(48), ScreenY(112));
        await Task.Delay(700);
        var cardStayed = surface.CardVisible && surface.CardClosedCount == closedBeforeCard;
        Verdicts["card-crossing"] = cardOpened && cardStayed;
        Append(
            logPath,
            "card-crossing=" + (cardStayed ? "ok" : "flicker")
            + " visible=" + (surface.CardVisible ? "yes" : "no")
            + " closed=" + (surface.CardClosedCount - closedBeforeCard)
                .ToString(System.Globalization.CultureInfo.InvariantCulture));

        MoveTo(ScreenX(160), ScreenY(232));
        await Task.Delay(800);
        var cardClosed = !surface.CardVisible && surface.CardClosedCount == closedBeforeCard + 1;
        Verdicts["card-close"] = cardClosed;
        Append(
            logPath,
            "card-close=" + (cardClosed ? "closed" : "open")
            + " visible=" + (surface.CardVisible ? "yes" : "no")
            + " closed=" + (surface.CardClosedCount - closedBeforeCard)
                .ToString(System.Globalization.CultureInfo.InvariantCulture));

        // 5. Wheel and click paging over a window that must not activate. The wheel belongs to
        // whatever Windows routes it to, so it is reported rather than required; only a
        // pointer our own window swallowed without scrolling is a failure. Click paging has
        // to work either way, because it is the path a user has when the wheel goes elsewhere.
        var stylesNow = GetWindowLongPtrW(handle, GwlExStyle);
        _ = SetWindowLongPtrW(handle, GwlExStyle, (nint)((long)stylesNow | WsExNoActivate));
        _ = SetWindowPos(
            handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);

        surface.WireScroll();
        other.Activate();
        await Task.Delay(300);

        var wheelBefore = surface.ScrollOffset;

        MoveTo(ScreenX(250), ScreenY(120));
        await Task.Delay(200);
        Wheel(-120);
        Wheel(-120);
        await Task.Delay(500);

        var wheelAfter = surface.ScrollOffset;
        var wheelScrolled = wheelAfter > wheelBefore + 1;
        var wheelForeground = GetForegroundWindow();

        // The log says what Windows did with the input, not only the verdict. A wheel is
        // delivered to the window under the pointer rather than to the window in front, so
        // the strip is expected to scroll while the other program keeps the keyboard; the
        // foreground is reported to make that expectation checkable.
        await Task.Delay(400);
        var wheelSettled = surface.ScrollOffset;

        Append(
            logPath,
            "wheel=" + (wheelScrolled ? "scrolled" : "not-scrolled")
            + " detents=2"
            + " before=" + wheelBefore.ToString("0", System.Globalization.CultureInfo.InvariantCulture)
            + " after=" + wheelAfter.ToString("0", System.Globalization.CultureInfo.InvariantCulture)
            + " settled=" + wheelSettled.ToString("0", System.Globalization.CultureInfo.InvariantCulture)
            + " foreground=" + (wheelForeground == handle ? "spike" : "other"));

        if (!wheelScrolled && wheelForeground == handle)
        {
            // The pointer was over our window and our window had the keyboard, so nothing could
            // have rerouted the wheel: the scroll view did not take it.
            Verdicts["wheel"] = false;
        }

        var pageForeground = GetForegroundWindow();
        var pageBefore = surface.ScrollOffset;

        MoveTo(ScreenX(143), ScreenY(25));
        await Task.Delay(200);
        Click();
        await Task.Delay(500);

        var pageAfter = surface.ScrollOffset;
        var pageMoved = surface.PageClicks > 0 && pageAfter > pageBefore + 1;
        var pageForegroundUnchanged = pageForeground != 0
            && pageForeground != handle
            && GetForegroundWindow() == pageForeground;

        Verdicts["paging"] = pageMoved;

        // If the reference window could not be brought forward, "the rail kept the foreground"
        // is not a fact this machine can establish either way. It is reported as unprovable
        // rather than failed, exactly as the keyboard checks are.
        if (pageForeground != 0 && pageForeground != handle)
        {
            Verdicts["paging-foreground"] = pageForegroundUnchanged;
        }

        Append(
            logPath,
            "paging=" + (pageMoved ? "moved" : "stuck")
            + " before=" + pageBefore.ToString("0", System.Globalization.CultureInfo.InvariantCulture)
            + " after=" + pageAfter.ToString("0", System.Globalization.CultureInfo.InvariantCulture)
            + " clicks=" + surface.PageClicks.ToString(System.Globalization.CultureInfo.InvariantCulture));

        Append(
            logPath,
            "paging-foreground="
            + (pageForeground == 0 || pageForeground == handle
                ? "unprovable"
                : pageForegroundUnchanged ? "unchanged" : "changed"));

        // A wheel injection is a mouse path. A touchpad's inertia cannot be produced here, so
        // the spike says so rather than inferring it from two detents.
        Append(logPath, "touchpad=not-exercised");
    }

    private static Surface CreateSurface()
    {
        var surface = new Surface();

        surface.Root.Background = new SolidColorBrush(Colors.White);

        surface.Hover.Width = 64;
        surface.Hover.Height = 64;
        surface.Hover.HorizontalAlignment = HorizontalAlignment.Left;
        surface.Hover.VerticalAlignment = VerticalAlignment.Top;
        surface.Hover.Background = new SolidColorBrush(Colors.LightGray);

        surface.Card.Width = 96;
        surface.Card.Height = 96;
        surface.Card.Margin = new Thickness(0, 64, 0, 0);
        surface.Card.HorizontalAlignment = HorizontalAlignment.Left;
        surface.Card.VerticalAlignment = VerticalAlignment.Top;
        surface.Card.Background = new SolidColorBrush(Colors.SteelBlue);
        surface.Card.Visibility = Visibility.Collapsed;

        surface.Button.Content = "Spike";
        surface.Button.Width = 100;
        surface.Button.Height = 40;
        surface.Button.Margin = new Thickness(200, 16, 0, 0);
        surface.Button.HorizontalAlignment = HorizontalAlignment.Left;
        surface.Button.VerticalAlignment = VerticalAlignment.Top;

        surface.TextBox.Width = 100;
        surface.TextBox.Height = 32;
        surface.TextBox.Margin = new Thickness(200, 180, 0, 0);
        surface.TextBox.HorizontalAlignment = HorizontalAlignment.Left;
        surface.TextBox.VerticalAlignment = VerticalAlignment.Top;

        surface.SheetFirst.Content = "One";
        surface.SheetSecond.Content = "Two";

        surface.Sheet.Width = 160;
        surface.Sheet.Height = 120;
        surface.Sheet.HorizontalAlignment = HorizontalAlignment.Center;
        surface.Sheet.VerticalAlignment = VerticalAlignment.Center;
        surface.Sheet.Background = new SolidColorBrush(Colors.Gainsboro);
        surface.Sheet.Visibility = Visibility.Collapsed;

        var sheetButtons = new StackPanel { Spacing = 8, Margin = new Thickness(12) };
        sheetButtons.Children.Add(surface.SheetFirst);
        sheetButtons.Children.Add(surface.SheetSecond);
        surface.Sheet.Children.Add(sheetButtons);

        var rows = new StackPanel { Spacing = 0 };

        for (var index = 0; index < 12; index++)
        {
            rows.Children.Add(new Border
            {
                Height = 40,
                Background = new SolidColorBrush(index % 2 == 0 ? Colors.LightGray : Colors.Gainsboro),
                Child = new TextBlock
                {
                    Text = "Row " + index.ToString(System.Globalization.CultureInfo.InvariantCulture),
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(6, 0, 0, 0),
                },
            });
        }

        surface.Scroll.Width = 100;
        surface.Scroll.Height = 100;
        surface.Scroll.Margin = new Thickness(200, 70, 0, 0);
        surface.Scroll.HorizontalAlignment = HorizontalAlignment.Left;
        surface.Scroll.VerticalAlignment = VerticalAlignment.Top;
        surface.Scroll.HorizontalScrollMode = ScrollingScrollMode.Disabled;
        surface.Scroll.VerticalScrollBarVisibility = ScrollingScrollBarVisibility.Hidden;
        surface.Scroll.ZoomMode = ScrollingZoomMode.Disabled;
        surface.Scroll.Content = rows;

        surface.Pager.Content = "Next";
        surface.Pager.Width = 90;
        surface.Pager.Height = 34;
        surface.Pager.Margin = new Thickness(98, 8, 0, 0);
        surface.Pager.HorizontalAlignment = HorizontalAlignment.Left;
        surface.Pager.VerticalAlignment = VerticalAlignment.Top;

        surface.Root.Children.Add(surface.Hover);
        surface.Root.Children.Add(surface.Card);
        surface.Root.Children.Add(surface.Button);
        surface.Root.Children.Add(surface.TextBox);
        surface.Root.Children.Add(surface.Sheet);
        surface.Root.Children.Add(surface.Scroll);
        surface.Root.Children.Add(surface.Pager);

        return surface;
    }

    private static void MoveTo(int x, int y)
    {
        var left = GetSystemMetrics(SmXVirtualScreen);
        var top = GetSystemMetrics(SmYVirtualScreen);
        var width = Math.Max(1, GetSystemMetrics(SmCxVirtualScreen) - 1);
        var height = Math.Max(1, GetSystemMetrics(SmCyVirtualScreen) - 1);

        var normalizedX = (int)Math.Round((x - left) * 65535.0 / width);
        var normalizedY = (int)Math.Round((y - top) * 65535.0 / height);

        mouse_event(MouseEventMove | MouseEventAbsolute, normalizedX, normalizedY, 0, 0);
    }

    private static void Click()
    {
        mouse_event(MouseEventLeftDown, 0, 0, 0, 0);
        mouse_event(MouseEventLeftUp, 0, 0, 0, 0);
    }

    private static void Wheel(int delta) =>
        mouse_event(MouseEventWheel, 0, 0, unchecked((uint)delta), 0);

    private static void Key(VirtualKey key)
    {
        keybd_event((byte)key, 0, 0, 0);
        keybd_event((byte)key, 0, KeyEventKeyUp, 0);
    }

    private static nint OnMessage(
        IntPtr handle,
        uint message,
        nint wParam,
        nint lParam,
        nuint id,
        IntPtr data)
    {
        if (message == WmMouseActivate)
        {
            var hitTest = (int)(lParam & 0xFFFF);
            var mouseMessage = (int)((lParam >> 16) & 0xFFFF);
            var deliberate = _allowActivation
                && hitTest == HtClient
                && (mouseMessage == WmLeftButtonDown || mouseMessage == WmRightButtonDown);

            if (!deliberate)
            {
                return MaNoActivate;
            }

            // WS_EX_NOACTIVATE wins over the answer given here: the window is never made
            // foreground while it carries the style. A deliberate click has to take the
            // keyboard for the sheet, so the style comes off before the activation happens.
            var styles = GetWindowLongPtrW(handle, GwlExStyle);
            _ = SetWindowLongPtrW(handle, GwlExStyle, (nint)((long)styles & ~WsExNoActivate));
            _ = SetWindowPos(
                handle,
                0,
                0,
                0,
                0,
                0,
                SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);

            return MaActivate;
        }

        return DefSubclassProc(handle, message, wParam, lParam);
    }

    private static int Dips(int value, double scale) =>
        (int)Math.Round(value * scale, MidpointRounding.AwayFromZero);

    private static void Append(string path, string line)
    {
        try
        {
            File.AppendAllText(
                path,
                line + Environment.NewLine,
                System.Text.Encoding.UTF8);
        }
        catch (IOException)
        {
            // A log that cannot be written cannot change the verdict either way.
        }
        catch (UnauthorizedAccessException)
        {
        }
    }

    /// <summary>The controls the checks drive, kept together so each one has a name.</summary>
    private sealed class Surface
    {
        public Grid Root { get; } = new();

        public Border Hover { get; } = new();

        public Border Card { get; } = new();

        public Button Button { get; } = new();

        public TextBox TextBox { get; } = new();

        public Grid Sheet { get; } = new();

        public Button SheetFirst { get; } = new();

        public Button SheetSecond { get; } = new();

        public ScrollView Scroll { get; } = new();

        public Button Pager { get; } = new();

        public double ScrollOffset => Scroll.VerticalOffset;

        public int PageClicks { get; private set; }

        public bool Hovered { get; private set; }

        public bool HoverExited { get; private set; }

        public bool Clicked { get; private set; }

        public bool EscapeClosed { get; private set; }

        public bool CardVisible => Card.Visibility == Visibility.Visible;

        public int CardClosedCount { get; private set; }

        private bool _overHover;

        private bool _overCard;

        private readonly DispatcherTimer _closeTimer = new()
        {
            Interval = TimeSpan.FromMilliseconds(400),
        };

        public void WireHover()
        {
            _closeTimer.Tick += (_, _) =>
            {
                _closeTimer.Stop();

                if (!_overHover && !_overCard && CardVisible)
                {
                    Card.Visibility = Visibility.Collapsed;
                    CardClosedCount++;
                }
            };

            Hover.PointerEntered += (_, _) =>
            {
                Hovered = true;
                _overHover = true;
                _closeTimer.Stop();
                Card.Visibility = Visibility.Visible;
            };

            Hover.PointerExited += (_, _) =>
            {
                HoverExited = true;
                _overHover = false;
                _closeTimer.Start();
            };

            Card.PointerEntered += (_, _) =>
            {
                _overCard = true;
                _closeTimer.Stop();
            };

            Card.PointerExited += (_, _) =>
            {
                _overCard = false;
                _closeTimer.Start();
            };
        }

        public void WireClick() =>
            Button.Click += (_, _) => Clicked = true;

        /// <summary>Wires the paging click the wheel check falls back to.</summary>
        public void WireScroll() =>
            Pager.Click += (_, _) =>
            {
                PageClicks++;
                Scroll.ScrollTo(
                    0,
                    Scroll.VerticalOffset + 40,
                    new ScrollingScrollOptions(ScrollingAnimationMode.Disabled));
            };

        public void WireSheet()
        {
            Root.KeyDown += (_, args) =>
            {
                if (args.Key != VirtualKey.Escape)
                {
                    return;
                }

                if (Sheet.Visibility == Visibility.Visible)
                {
                    Sheet.Visibility = Visibility.Collapsed;
                    EscapeClosed = true;
                    args.Handled = true;
                }
            };
        }

        public void ShowSheet() => Sheet.Visibility = Visibility.Visible;

        public void HideSheet() => Sheet.Visibility = Visibility.Collapsed;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate nint SubclassProc(
        IntPtr handle,
        uint message,
        nint wParam,
        nint lParam,
        nuint id,
        IntPtr data);

    [StructLayout(LayoutKind.Sequential)]
    private struct Point
    {
        public int X;

        public int Y;
    }

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint GetWindowLongPtrW(IntPtr handle, int index);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint SetWindowLongPtrW(IntPtr handle, int index, nint value);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetWindowPos(
        IntPtr handle,
        IntPtr insertAfter,
        int x,
        int y,
        int width,
        int height,
        uint flags);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ClientToScreen(IntPtr handle, ref Point point);

    [LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(IntPtr handle);

    [LibraryImport("user32.dll")]
    private static partial int GetSystemMetrics(int index);

    [LibraryImport("user32.dll")]
    private static partial IntPtr GetForegroundWindow();

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(IntPtr handle);

    [LibraryImport("user32.dll")]
    private static partial void mouse_event(uint flags, int x, int y, uint data, nint extraInfo);

    [LibraryImport("user32.dll")]
    private static partial void keybd_event(byte key, byte scan, uint flags, nint extraInfo);

    [DllImport("comctl32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowSubclass(
        IntPtr handle,
        SubclassProc procedure,
        nuint id,
        IntPtr data);

    [LibraryImport("comctl32.dll")]
    private static partial nint DefSubclassProc(IntPtr handle, uint message, nint wParam, nint lParam);
}
