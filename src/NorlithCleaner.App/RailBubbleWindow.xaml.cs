using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Settings;
using Windows.Foundation;
using Windows.Graphics;
using WinRT.Interop;

namespace NorlithCleaner;

/// <summary>
/// One of the panels beside the rail - a gauge's card or the control sheet - as a window.
/// </summary>
/// <remarks>
/// <para>
/// Each panel is its own window, sized to its own content. That is the whole point: a panel
/// that shares a window with the strip forces the window to be the size of everything it can
/// show at once, and every pixel between the shapes belongs to the window. Those pixels used
/// to be made see-through, which WinUI does not support: the platform keeps the window's
/// background opaque and the only way around it was a window region, which the same platform
/// then draws over with its own rounded corner and shadow.
/// </para>
/// <para>
/// A window that is only as big as its panel has nothing to hide. It paints a theme colour
/// edge to edge, and the window manager rounds its corners and gives it a shadow the way it
/// does for any other window, because that is what it is.
/// </para>
/// <para>
/// The panel never takes the keyboard by accident. It carries <c>WS_EX_NOACTIVATE</c>, so
/// hovering it cannot pull focus away from what the user is typing into, and a click on one of
/// its buttons still arrives. It also carries <c>WS_EX_TOOLWINDOW</c>, is owned by the rail,
/// and is kept out of the task switcher, so it behaves like part of the rail rather than like
/// a program.
/// </para>
/// </remarks>
public sealed partial class RailBubbleWindow : Window
{
    private const int GwlExStyle = -20;
    private const int GwlHwndParent = -8;
    private const long WsExNoActivate = 0x08000000;
    private const long WsExToolWindow = 0x00000080;

    private const uint SwpNoMove = 0x0001;
    private const uint SwpNoSize = 0x0002;
    private const uint SwpNoZOrder = 0x0004;
    private const uint SwpNoActivate = 0x0010;
    private const uint SwpFrameChanged = 0x0020;

    private const int SwHide = 0;
    private const int SwShowNoActivate = 4;

    private const int DwmaUseImmersiveDarkMode = 20;
    private const int DwmaWindowCornerPreference = 33;
    private const int DwmaBorderColor = 34;
    private const int DwmWindowCornerRound = 2;
    private const int DwmwaColorNone = unchecked((int)0xFFFFFFFE);

    private nint _handle;
    private nint _previousForeground;
    private bool _revealed;
    private bool _placed;
    private RectInt32 _lastRect;

    /// <summary>Creates a panel window.</summary>
    /// <param name="title">The window's title, which only the window manager ever sees.</param>
    public RailBubbleWindow(string title)
    {
        Title = title;

        InitializeComponent();

        ConfigureWindow();

        Root.PointerEntered += (_, _) => PointerEntered?.Invoke(this, EventArgs.Empty);
        Root.PointerExited += (_, _) => PointerExited?.Invoke(this, EventArgs.Empty);
        Root.KeyDown += (_, args) => KeyDown?.Invoke(this, args);
    }

    /// <summary>The panel's content, which the rail fills in.</summary>
    public StackPanel Panel => Body;

    /// <summary>The panel's root element, for the self-check to measure and scale.</summary>
    internal FrameworkElement CheckRoot => Root;

    /// <summary>The panel's actual client rectangle on screen, in physical pixels.</summary>
    /// <returns>The client rectangle, or an empty rectangle when it cannot be read.</returns>
    public RectInt32 ClientBoundsForCheck()
    {
        var client = default(NativeRect);
        var origin = default(NativePoint);

        if (_handle == 0
            || !GetClientRect(_handle, ref client)
            || !ClientToScreen(_handle, ref origin))
        {
            return default;
        }

        return new RectInt32(
            origin.X,
            origin.Y,
            client.Right - client.Left,
            client.Bottom - client.Top);
    }

    /// <summary>Switches this panel to a fixed heading over a scrolling body.</summary>
    /// <remarks>
    /// A card is one short stack and uses <see cref="Panel"/>. The larger reading panel has a
    /// heading and a Close that stay where they are while its content scrolls, which a single
    /// stack cannot express: the stack measures its children at their full height, so a long
    /// list would push the heading out of the window instead of scrolling under it.
    /// </remarks>
    public void ShowSections()
    {
        BodyScroller.Visibility = Visibility.Collapsed;
        Sections.Visibility = Visibility.Visible;
    }

    /// <summary>The heading of a sectioned panel, which scrolls with nothing.</summary>
    public Grid SectionHeader => Header;

    /// <summary>The scrolling body of a sectioned panel.</summary>
    public StackPanel SectionBody => SectionContent;

    /// <summary>Whether the panel is on screen for the rail it belongs to.</summary>
    public bool IsOpen { get; private set; }

    /// <summary>The scrollable height of a sectioned panel's body, in DIPs.</summary>
    public double BodyScrollableHeightForCheck
    {
        get
        {
            Scroller.UpdateLayout();
            return Scroller.ScrollableHeight;
        }
    }

    /// <summary>The visible height of a sectioned panel's body, in DIPs.</summary>
    public double BodyViewportHeightForCheck
    {
        get
        {
            Scroller.UpdateLayout();
            return Scroller.ViewportHeight;
        }
    }

    /// <summary>The vertical scroll offset of a sectioned panel's body, in DIPs.</summary>
    public double BodyVerticalOffsetForCheck => Scroller.VerticalOffset;

    /// <summary>Scrolls a sectioned panel's body to its last row for the self-check.</summary>
    public void ScrollBodyToEndForCheck()
    {
        Scroller.UpdateLayout();
        _ = Scroller.ChangeView(null, Scroller.ScrollableHeight, null, true);
    }

    /// <summary>The scrollable height of a simple panel's body, in DIPs.</summary>
    public double PanelScrollableHeightForCheck
    {
        get
        {
            BodyScroller.UpdateLayout();
            return BodyScroller.ScrollableHeight;
        }
    }

    /// <summary>The visible height of a simple panel's body, in DIPs.</summary>
    public double PanelViewportHeightForCheck
    {
        get
        {
            BodyScroller.UpdateLayout();
            return BodyScroller.ViewportHeight;
        }
    }

    /// <summary>The vertical scroll offset of a simple panel's body, in DIPs.</summary>
    public double PanelVerticalOffsetForCheck => BodyScroller.VerticalOffset;

    /// <summary>Scrolls a simple panel's body to its last control for the self-check.</summary>
    public void ScrollPanelToEndForCheck()
    {
        BodyScroller.UpdateLayout();
        _ = BodyScroller.ChangeView(null, BodyScroller.ScrollableHeight, null, true);
    }

    /// <summary>The panel's native handle, for the self-check to picture it.</summary>
    public nint Handle => _handle;

    /// <summary>The rectangle the panel was last given, in physical pixels.</summary>
    /// <remarks>
    /// Read by the self-check to say where a card actually sits. The rail knows the rectangle
    /// it asked for, but the window is the thing on the screen, so the rectangle that was
    /// applied is the one that is measured.
    /// </remarks>
    public RectInt32 PlacedRect => _lastRect;

    /// <summary>Raised when the pointer arrives over the panel.</summary>
    public event EventHandler? PointerEntered;

    /// <summary>Raised when the pointer leaves the panel.</summary>
    public event EventHandler? PointerExited;

    /// <summary>Raised when a key is pressed while the panel has the keyboard.</summary>
    public event EventHandler<KeyRoutedEventArgs>? KeyDown;

    /// <summary>Whether this panel is the window in front, and so has the keyboard.</summary>
    public bool HasKeyboard => _handle != 0 && GetForegroundWindow() == _handle;

    /// <summary>Takes the keyboard for a deliberate keyboard request.</summary>
    /// <remarks>
    /// The panel is normally no-activate: a card that opens under the pointer must never take
    /// the keyboard from what the user is typing into. A right-click on the rail is a request
    /// for the keyboard, and this is the one path that grants it. The foreground that was
    /// there is remembered so Escape can hand it back.
    /// </remarks>
    public void BeginKeyboard()
    {
        if (_handle == 0)
        {
            return;
        }

        var foreground = GetForegroundWindow();

        if (foreground != 0 && foreground != _handle)
        {
            _previousForeground = foreground;
        }

        SetNoActivate(false);
        _ = SetForegroundWindow(_handle);
    }

    /// <summary>Puts the panel back to no-activate and hands the keyboard back.</summary>
    /// <remarks>
    /// The keyboard is only handed back when this panel still holds it. A user who has moved
    /// to another program has already made the choice, and putting the old window back in
    /// front would take them away from it.
    /// </remarks>
    public void EndKeyboard()
    {
        SetNoActivate(true);

        if (_previousForeground != 0 && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(_previousForeground);
        }

        _previousForeground = 0;
    }

    /// <summary>Moves focus to the first enabled control in the panel.</summary>
    public void FocusFirst()
    {
        foreach (var child in Panel.Children)
        {
            if (child is Control control && control.IsEnabled && control.Focus(FocusState.Programmatic))
            {
                return;
            }
        }
    }

    /// <summary>Makes the panel a child of the rail in the window manager's order.</summary>
    /// <param name="owner">The rail's native handle.</param>
    /// <remarks>
    /// An owned window stays above its owner, leaves the task bar and the task switcher alone,
    /// and is destroyed with the rail. Without an owner a panel can end up behind the strip it
    /// belongs to as soon as anything else is brought forward.
    /// </remarks>
    public void Own(nint owner)
    {
        if (_handle != 0 && owner != 0)
        {
            _ = SetWindowLongPtrW(_handle, GwlHwndParent, owner);
        }
    }

    /// <summary>Paints the panel in the theme the rest of the program is using.</summary>
    /// <param name="theme">The app's theme setting.</param>
    public void ApplyTheme(AppTheme theme)
    {
        var element = theme switch
        {
            AppTheme.Light => ElementTheme.Light,
            AppTheme.Dark => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };

        if (Root.RequestedTheme != element)
        {
            Root.RequestedTheme = element;
        }

        if (_handle != 0 && theme != AppTheme.System)
        {
            var dark = theme == AppTheme.Dark ? 1 : 0;
            _ = DwmSetWindowAttribute(_handle, DwmaUseImmersiveDarkMode, ref dark, sizeof(int));
        }
    }

    /// <summary>The colour the panel is painted with, for measuring contrast against it.</summary>
    public Windows.UI.Color Surface => Root.Background is SolidColorBrush brush
        ? brush.Color
        : Windows.UI.Color.FromArgb(0xFF, 0x20, 0x20, 0x20);

    /// <summary>Measures the panel at a given width and returns the height it needs.</summary>
    /// <param name="widthDips">Width the panel is drawn at, in DIPs.</param>
    /// <param name="minimumDips">Height to use when the content is shorter than that.</param>
    /// <param name="maximumDips">Height the content may not exceed.</param>
    /// <returns>The height the panel takes, in DIPs.</returns>
    /// <remarks>
    /// The panel is measured before the window is sized, so the window is created at the size
    /// of its content rather than resized to it after appearing. Measuring the tree directly
    /// rather than waiting for a layout pass is what keeps that to one step: the figures only
    /// arrive twice a second, and a panel that appeared at its old height first would flicker.
    /// </remarks>
    public double MeasureContent(double widthDips, double minimumDips, double maximumDips)
    {
        var width = double.IsFinite(widthDips) && widthDips > 0 ? widthDips : 1;
        var ceiling = double.IsFinite(maximumDips) && maximumDips > 0
            ? maximumDips
            : double.PositiveInfinity;
        var floor = Math.Min(Math.Max(minimumDips, 0), ceiling);

        Root.Width = width;
        Root.Height = double.NaN;
        Root.Measure(new Size(width, double.PositiveInfinity));

        var height = Root.DesiredSize.Height;

        if (!(height > 0))
        {
            // A tree that has never been laid out can report nothing on the first pass. One
            // forced layout gives it the figures it was missing, and the reading below is then
            // the real one rather than a guess.
            Root.UpdateLayout();
            Root.Measure(new Size(width, double.PositiveInfinity));

            height = Root.DesiredSize.Height;
        }

        height = double.IsNaN(height) || height <= 0
            ? floor
            : Math.Clamp(Math.Ceiling(height), floor, ceiling);

        Root.Height = height;

        return height;
    }

    /// <summary>Sizes and places the panel without showing it.</summary>
    /// <param name="layout">The rectangle the panel takes, in physical pixels.</param>
    public void Place(RailLayout layout)
    {
        ArgumentNullException.ThrowIfNull(layout);

        var scale = layout.Scale <= 0 ? 1 : layout.Scale;
        var width = layout.Width / scale;
        var height = layout.Height / scale;

        Root.Width = width;
        Root.Height = height;

        var rect = new RectInt32(layout.X, layout.Y, layout.Width, layout.Height);

        if (_placed
            && rect.X == _lastRect.X
            && rect.Y == _lastRect.Y
            && rect.Width == _lastRect.Width
            && rect.Height == _lastRect.Height
            && ClientMatches(rect))
        {
            return;
        }

        _placed = true;
        _lastRect = rect;

        RailWindowPlacement.PlaceClient(AppWindow, _handle, rect);
    }

    private bool ClientMatches(RectInt32 rect)
    {
        if (_handle == 0)
        {
            return false;
        }

        var client = default(NativeRect);
        var origin = default(NativePoint);

        if (!GetClientRect(_handle, ref client) || !ClientToScreen(_handle, ref origin))
        {
            return false;
        }

        return origin.X == rect.X
            && origin.Y == rect.Y
            && client.Right - client.Left == rect.Width
            && client.Bottom - client.Top == rect.Height;
    }

    /// <summary>Shows the panel where it was last placed.</summary>
    public void Show()
    {
        if (IsOpen)
        {
            return;
        }

        IsOpen = true;

        if (_revealed)
        {
            _ = ShowWindow(_handle, SwShowNoActivate);
            return;
        }

        // The first showing is the one that puts the panel's content on the screen; a window
        // that has only been hidden and shown again keeps what it drew. The foreground is
        // asked back straight afterwards, so a panel opened under the pointer cannot take the
        // keyboard from the program the user is working in.
        var foreground = GetForegroundWindow();

        AppWindow.Show();
        Activate();

        if (foreground != 0 && foreground != _handle && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(foreground);
        }

        _revealed = true;
    }

    /// <summary>Takes the panel off the screen, keeping it ready to be shown again.</summary>
    public void Hide()
    {
        if (!IsOpen)
        {
            return;
        }

        IsOpen = false;

        if (_handle != 0)
        {
            _ = ShowWindow(_handle, SwHide);
        }
    }

    private void ConfigureWindow()
    {
        AppWindow.SetPresenter(AppWindowPresenterKind.Overlapped);

        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.SetBorderAndTitleBar(hasBorder: false, hasTitleBar: false);
            presenter.IsResizable = false;
            presenter.IsMaximizable = false;
            presenter.IsMinimizable = false;
            presenter.IsAlwaysOnTop = true;
        }

        // A panel is part of the rail, not a window of its own: it never appears in the task
        // bar or the task switcher, and it is never the thing the user closes.
        AppWindow.IsShownInSwitchers = false;

        _handle = Win32Interop.GetWindowFromWindowId(AppWindow.Id);

        var styles = GetWindowLongPtrW(_handle, GwlExStyle);

        _ = SetWindowLongPtrW(
            _handle,
            GwlExStyle,
            (nint)((long)styles | WsExNoActivate | WsExToolWindow));

        _ = SetWindowPos(
            _handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);

        // The round is the window manager's, not a corner painted by XAML: the panel is opaque
        // and fills its window, so a painted radius would leave the window's own colour in the
        // corners. Asking for it explicitly keeps the panel rounded even where a policy or an
        // older build would otherwise give it a square window.
        var round = DwmWindowCornerRound;
        _ = DwmSetWindowAttribute(_handle, DwmaWindowCornerPreference, ref round, sizeof(int));

        // No outline is drawn around the panel; the theme's own surface is the edge.
        var noBorder = DwmwaColorNone;
        _ = DwmSetWindowAttribute(_handle, DwmaBorderColor, ref noBorder, sizeof(int));

        // The panel exists before it is needed, so the first hover does not pay for a window.
        // It is hidden here as well: a window that was created a moment ago is not to be seen
        // at a default size and place while the rail is still starting.
        AppWindow.Hide();
    }

    private void SetNoActivate(bool noActivate)
    {
        var styles = GetWindowLongPtrW(_handle, GwlExStyle);
        var updated = noActivate
            ? (long)styles | WsExNoActivate
            : (long)styles & ~WsExNoActivate;

        _ = SetWindowLongPtrW(_handle, GwlExStyle, (nint)updated);
        _ = SetWindowPos(
            _handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);
    }

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint GetWindowLongPtrW(nint handle, int index);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint SetWindowLongPtrW(nint handle, int index, nint value);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetWindowPos(
        nint handle,
        nint after,
        int x,
        int y,
        int width,
        int height,
        uint flags);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ShowWindow(nint handle, int command);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint handle);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetClientRect(nint handle, ref NativeRect rect);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ClientToScreen(nint handle, ref NativePoint point);

    [LibraryImport("dwmapi.dll")]
    private static partial int DwmSetWindowAttribute(nint handle, int attribute, ref int value, int size);

    /// <summary>Scales text in this panel for the self-check's text-scale scenario.</summary>
    /// <param name="factor">The text scale to simulate, where 2 is 200%.</param>
    /// <param name="originals">The base sizes of the elements, kept so a later call can restore them.</param>
    internal void ScaleTextForCheck(double factor, IDictionary<FrameworkElement, double> originals) =>
        ScaleTextForCheck(Root, factor, originals);

    /// <summary>Scales text in a subtree, disabling automatic scaling so the factor applies once.</summary>
    /// <param name="element">The root of the subtree.</param>
    /// <param name="factor">The text scale to simulate.</param>
    /// <param name="originals">The base sizes of the elements, kept so a later call can restore them.</param>
    internal static void ScaleTextForCheck(
        FrameworkElement element,
        double factor,
        IDictionary<FrameworkElement, double> originals)
    {
        if (element is TextBlock text)
        {
            if (!originals.TryGetValue(element, out var baseSize))
            {
                baseSize = text.FontSize;
                originals[element] = baseSize;
            }

            text.IsTextScaleFactorEnabled = false;
            text.FontSize = baseSize * factor;
        }
        else if (element is Control control)
        {
            if (!originals.TryGetValue(element, out var baseSize))
            {
                baseSize = control.FontSize;
                originals[element] = baseSize;
            }

            control.IsTextScaleFactorEnabled = false;
            control.FontSize = baseSize * factor;
        }

        Walk(element, child => ScaleTextForCheck(child, factor, originals));
    }

    /// <summary>Restores text sizes changed by <see cref="ScaleTextForCheck(double, IDictionary{FrameworkElement, double})"/>.</summary>
    /// <param name="originals">The base sizes recorded when the text was scaled.</param>
    internal void ResetTextScaleForCheck(IDictionary<FrameworkElement, double> originals) =>
        ResetTextScaleForCheck(Root, originals);

    /// <summary>Restores text sizes in a subtree.</summary>
    /// <param name="element">The root of the subtree.</param>
    /// <param name="originals">The base sizes recorded when the text was scaled.</param>
    internal static void ResetTextScaleForCheck(
        FrameworkElement element,
        IDictionary<FrameworkElement, double> originals)
    {
        if (originals.TryGetValue(element, out var baseSize))
        {
            if (element is TextBlock text)
            {
                text.FontSize = baseSize;
                text.IsTextScaleFactorEnabled = true;
            }
            else if (element is Control control)
            {
                control.FontSize = baseSize;
                control.IsTextScaleFactorEnabled = true;
            }
        }

        Walk(element, child => ResetTextScaleForCheck(child, originals));
    }

    private static void Walk(FrameworkElement element, Action<FrameworkElement> visit)
    {
        switch (element)
        {
            case Panel panel:
                foreach (var child in panel.Children)
                {
                    if (child is FrameworkElement framework)
                    {
                        visit(framework);
                    }
                }

                break;

            case Border { Child: FrameworkElement child }:
                visit(child);
                break;

            case ContentControl { Content: FrameworkElement content }:
                visit(content);
                break;

            case UserControl { Content: FrameworkElement content }:
                visit(content);
                break;
        }
    }

    /// <summary>A rectangle in physical pixels.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRect
    {
        /// <summary>Left edge.</summary>
        public int Left;

        /// <summary>Top edge.</summary>
        public int Top;

        /// <summary>Right edge.</summary>
        public int Right;

        /// <summary>Bottom edge.</summary>
        public int Bottom;
    }

    /// <summary>A point in screen coordinates.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint
    {
        /// <summary>Horizontal position.</summary>
        public int X;

        /// <summary>Vertical position.</summary>
        public int Y;
    }
}
