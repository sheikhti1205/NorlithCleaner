namespace NorlithCleaner.Core.Monitoring;

/// <summary>How much of the side rail is on the screen.</summary>
public enum RailVisibility
{
    /// <summary>The strip and its controls are shown.</summary>
    Visible,

    /// <summary>Only the small handle is shown, or nothing once the pointer has left it.</summary>
    Handle,

    /// <summary>Nothing is shown because the program in front must not be covered.</summary>
    Obscured,
}

/// <summary>Which panel is open beside the strip, if any.</summary>
public enum RailPanel
{
    /// <summary>No panel; the strip is bare.</summary>
    None,

    /// <summary>The small card for one reading.</summary>
    HoverCard,

    /// <summary>The actions bubble opened from the tab.</summary>
    Actions,

    /// <summary>The large panel for one reading.</summary>
    Details,
}

/// <summary>
/// The side rail's interaction as one value: what is shown, what is open, and what the
/// pointer has done, without a window and without a timer.
/// </summary>
/// <remarks>
/// <para>
/// Every method takes the current time as a monotonic millisecond count. Nothing here starts
/// a timer or reads a clock, so the rules that make a three-second reveal feel deliberate can
/// be tested at any speed, and the window that owns this value only has to ask
/// <see cref="Advance"/> whether a deadline has passed.
/// </para>
/// <para>
/// The state is small on purpose. A reading's value, a chart or a window's colour is not part
/// of it; those arrive from elsewhere. This type answers one question: given the pointer,
/// the tab, the Hide button and the policy in front, what should be on screen next.
/// </para>
/// </remarks>
public sealed class RailSideState
{
    /// <summary>How long the pointer may rest on a gauge before its card opens.</summary>
    public int GaugeDwellMs { get; set; } = 180;

    /// <summary>How long the pointer may take to cross the gap into an open card.</summary>
    public int CardCloseDelayMs { get; set; } = 400;

    /// <summary>How long the actions bubble survives a pointer that left it.</summary>
    public int ActionsCloseDelayMs { get; set; } = 650;

    /// <summary>How long the reference has to reach the other rail surface across the gap.</summary>
    public int GapGraceMs { get; set; } = 150;

    /// <summary>The distance a press must travel before it is a drag rather than a click.</summary>
    public const double DragThresholdDips = 6;

    /// <summary>Whether the rail hides itself some time after the pointer leaves.</summary>
    public bool AutoHideEnabled { get; set; }

    /// <summary>How long the rail waits after the pointer leaves before it hides itself.</summary>
    public int AutoHideDelayMs { get; set; } = 4_000;

    /// <summary>How long the pointer must rest on the handle before the rail appears.</summary>
    public int RevealDelayMs { get; set; } = 3_000;

    /// <summary>What is on the screen.</summary>
    public RailVisibility Visibility { get; private set; } = RailVisibility.Visible;

    /// <summary>Which panel is open, if any.</summary>
    public RailPanel Panel { get; private set; }

    /// <summary>The reading the open panel belongs to, or null when no panel is open.</summary>
    public RailItem? PanelItem { get; private set; }

    /// <summary>The reading under the pointer, or null.</summary>
    public RailItem? HoveredItem { get; private set; }

    /// <summary>Whether a rail strip is reserved, which turns every retreat rule off.</summary>
    public bool Docked { get; private set; }

    /// <summary>Whether the pointer is over the strip.</summary>
    public bool PointerInStrip { get; private set; }

    /// <summary>Whether the pointer is over the hidden handle.</summary>
    public bool PointerInHandle { get; private set; }

    /// <summary>Whether the pointer is over the open card.</summary>
    public bool PointerInCard { get; private set; }

    /// <summary>Whether the pointer is over the tab or the actions bubble.</summary>
    public bool PointerInActions { get; private set; }

    /// <summary>Whether a press on the handle has become a drag.</summary>
    public bool Dragging { get; private set; }

    /// <summary>Whether the readings are being scrolled.</summary>
    public bool Scrolling { get; private set; }

    /// <summary>Whether a cleanup started from the rail is still running.</summary>
    public bool Cleaning { get; private set; }

    /// <summary>When the handle should reveal the rail, as a monotonic millisecond count.</summary>
    public long? RevealDeadline { get; private set; }

    /// <summary>When the strip should hide itself, as a monotonic millisecond count.</summary>
    public long? AutoHideDeadline { get; private set; }

    /// <summary>When the open panel should close, as a monotonic millisecond count.</summary>
    public long? CloseDeadline { get; private set; }

    /// <summary>When the hovered gauge's card should open, as a monotonic millisecond count.</summary>
    public long? DwellDeadline { get; private set; }

    /// <summary>Whether the next gauge entry needs a fresh dwell before a card opens.</summary>
    /// <remarks>
    /// Set after scrolling, a reveal or an open panel, so a pointer that happens to end up
    /// over a row while the strip is still moving does not open a card for a reading it
    /// never rested on.
    /// </remarks>
    public bool NeedsFreshDwell { get; private set; }

    /// <summary>Whether anything a window draws has changed since the last call to take it.</summary>
    public bool HasChanged { get; private set; }

    /// <summary>Whether the rail should ask the sampler for a fresh reading now.</summary>
    public bool WantsSample { get; private set; }

    private bool _pressing;
    private bool _pressFromHandle;
    private bool _requireHandleReentry;
    private RailVisibility _resumeAfterSuppression = RailVisibility.Visible;
    private bool _resumeHandleRequiresReentry;

    /// <summary>Marks the surface as repainted and clears the change flag.</summary>
    /// <returns>True when the caller should re-apply the surfaces.</returns>
    public bool TakeChanged()
    {
        var changed = HasChanged;
        HasChanged = false;

        return changed;
    }

    /// <summary>Marks the sample request as served.</summary>
    /// <returns>True when the window should request a reading.</returns>
    public bool TakeSample()
    {
        var wanted = WantsSample;
        WantsSample = false;

        return wanted;
    }

    /// <summary>Starts the rail in the state the policy in front allows.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <param name="obscured">Whether the program in front hides the rail.</param>
    /// <param name="docked">Whether the strip is actually reserved this launch.</param>
    public void Start(long now, bool obscured, bool docked)
    {
        Docked = docked;
        Panel = RailPanel.None;
        PanelItem = null;
        HoveredItem = null;
        Dragging = false;
        Scrolling = false;
        NeedsFreshDwell = false;
        PointerInStrip = false;
        PointerInHandle = false;
        PointerInCard = false;
        PointerInActions = false;
        _pressing = false;
        _pressFromHandle = false;
        _requireHandleReentry = false;
        ClearDeadlines();

        if (docked)
        {
            Visibility = RailVisibility.Visible;
        }
        else
        {
            Visibility = obscured ? RailVisibility.Obscured : RailVisibility.Visible;
            _resumeAfterSuppression = RailVisibility.Visible;
        }

        Mark();
    }

    /// <summary>Records a real dock reservation coming or going.</summary>
    /// <param name="docked">Whether the strip is reserved.</param>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <remarks>
    /// Entering a reservation shows the strip and stops every retreat, keeping the saved
    /// switches untouched. Leaving it returns to a floating rail that is visible at once and
    /// re-evaluated against what is in front, because a reserved strip was covered by the
    /// fullscreen and exclusion rules only while it floated.
    /// </remarks>
    public void SetDocked(bool docked, long now)
    {
        if (Docked == docked)
        {
            return;
        }

        Docked = docked;
        Panel = RailPanel.None;
        PanelItem = null;
        HoveredItem = null;
        Dragging = false;
        Scrolling = false;
        NeedsFreshDwell = false;
        _pressing = false;
        _pressFromHandle = false;
        _requireHandleReentry = false;
        ClearDeadlines();

        Visibility = RailVisibility.Visible;
        _resumeAfterSuppression = RailVisibility.Visible;

        if (!docked)
        {
            // The next foreground answer decides whether the returned floating rail hides.
            WantsSample = true;
        }

        Mark();
    }

    /// <summary>Hands the rail to the Hide button, or to a policy that must cover it.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when the rail moved to the handle.</returns>
    /// <remarks>
    /// Works with auto-hide off: Hide is a deliberate act and does not need the timer. A
    /// handle that lands under the pointer waits for a leave and a new entry, or for a
    /// press, so the strip cannot bounce back the instant it left.
    /// </remarks>
    public bool Hide(long now)
    {
        if (Docked || Visibility != RailVisibility.Visible)
        {
            return false;
        }

        var stripHadPointer = PointerInStrip || PointerInHandle;

        ClosePanels();
        Dragging = false;
        Scrolling = false;
        HoveredItem = null;
        PointerInStrip = false;
        PointerInCard = false;
        PointerInActions = false;
        ClearDeadlines();

        Visibility = RailVisibility.Handle;
        PointerInHandle = stripHadPointer;
        _requireHandleReentry = stripHadPointer;
        _pressing = false;
        _pressFromHandle = false;

        Mark();

        return true;
    }

    /// <summary>Shows the strip again, as the reveal or a deliberate request does.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <remarks>
    /// The strip always comes back bare. A card that was open when the strip was hidden was
    /// about a reading nobody is looking at any more, and reopening it over the returned
    /// strip would put a panel on screen without a request for it.
    /// </remarks>
    public void Reveal(long now)
    {
        if (Docked || Visibility == RailVisibility.Obscured)
        {
            return;
        }

        ClosePanels();
        Dragging = false;
        Scrolling = false;
        HoveredItem = null;
        PointerInHandle = false;
        PointerInCard = false;
        PointerInActions = false;
        ClearDeadlines();
        NeedsFreshDwell = false;

        Visibility = RailVisibility.Visible;
        _requireHandleReentry = false;
        _pressing = false;
        _pressFromHandle = false;
        WantsSample = true;

        Mark();
    }

    /// <summary>Records that the pointer arrived over the hidden handle.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <remarks>
    /// A handle that appears under a pointer that never moved does not count as hovering it.
    /// The first entry after a Hide, a reveal or a policy change therefore arms nothing, and
    /// the reveal waits for a leave and a new entry or for a press.
    /// </remarks>
    public void EnterHandle(long now)
    {
        PointerInHandle = true;

        if (Docked || Visibility != RailVisibility.Handle || _requireHandleReentry)
        {
            Mark();
            return;
        }

        if (RevealDeadline is null)
        {
            RevealDeadline = now + Math.Max(RevealDelayMs, 0);
        }

        Mark();
    }

    /// <summary>Records that the pointer left the hidden handle.</summary>
    /// <remarks>
    /// Leaving is also what clears the leave-and-enter requirement, so the next entry can
    /// start a reveal normally.
    /// </remarks>
    public void LeaveHandle()
    {
        PointerInHandle = false;
        _requireHandleReentry = false;
        RevealDeadline = null;

        Mark();
    }

    /// <summary>Records a left press on the handle or on a bare end of the strip.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <param name="fromHandle">Whether the press started on the hidden handle.</param>
    /// <remarks>
    /// A press cancels a pending reveal: holding the rail is the user telling it what they
    /// want, and a timer firing under the press would move the strip out from under the drag
    /// that is about to begin. A press on the bare strip can still become a drag, but it can
    /// never become a click that reveals something the user is already looking at.
    /// </remarks>
    public void Press(long now, bool fromHandle)
    {
        if (Docked || Visibility == RailVisibility.Obscured)
        {
            return;
        }

        if (fromHandle && Visibility != RailVisibility.Handle)
        {
            return;
        }

        _pressing = true;
        _pressFromHandle = fromHandle;
        Dragging = false;
        RevealDeadline = null;

        Mark();
    }

    /// <summary>Records that the press has travelled far enough to be a drag.</summary>
    /// <param name="verticalDips">How far the pointer has moved along the edge.</param>
    /// <returns>True when this press is now a drag.</returns>
    /// <remarks>
    /// Only travel along the edge counts. A press that wanders sideways is still a click as
    /// long as it comes back, and sideways motion never repositions the rail or flips it to
    /// the other edge.
    /// </remarks>
    public bool MovePress(double verticalDips)
    {
        if (!_pressing)
        {
            return false;
        }

        if (!Dragging && Math.Abs(verticalDips) >= DragThresholdDips)
        {
            Dragging = true;
            ClearDeadlines();
        }

        return Dragging;
    }

    /// <summary>Records that the press ended.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <param name="onHandle">Whether the pointer was still over the handle at release.</param>
    /// <returns>True when the release revealed the rail.</returns>
    /// <remarks>
    /// A release that followed a drag never counts as a click, even when the pointer has
    /// travelled back to where it started: the strip has moved, and a second meaning for the
    /// same gesture would be a surprise. A release off the handle does not reveal either.
    /// </remarks>
    public bool ReleasePress(long now, bool onHandle)
    {
        if (!_pressing)
        {
            return false;
        }

        var wasDrag = Dragging;
        var clicked = !wasDrag && _pressFromHandle && onHandle;

        _pressing = false;
        _pressFromHandle = false;
        Dragging = false;

        if (clicked)
        {
            Reveal(now);
            return true;
        }

        Mark();

        return false;
    }

    /// <summary>Abandons a press without revealing anything.</summary>
    /// <remarks>
    /// Capture loss, Escape and a policy change all end a gesture without the user
    /// completing it, and none of them is a click.
    /// </remarks>
    public void CancelPress()
    {
        if (!_pressing && !Dragging)
        {
            return;
        }

        _pressing = false;
        _pressFromHandle = false;
        Dragging = false;
        Scrolling = false;

        Mark();
    }

    /// <summary>Records that the pointer entered the strip.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void EnterStrip(long now)
    {
        if (Visibility != RailVisibility.Visible)
        {
            return;
        }

        PointerInStrip = true;
        AutoHideDeadline = null;
        CloseDeadline = null;

        Mark();
    }

    /// <summary>Records that the pointer left the strip.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <remarks>
    /// An open card gets its grace first, and the auto-hide wait starts when that card has
    /// closed with the pointer still outside. Arming both at once would let the strip vanish
    /// while the pointer was still on its way into the card.
    /// </remarks>
    public void LeaveStrip(long now)
    {
        PointerInStrip = false;
        HoveredItem = null;
        DwellDeadline = null;
        NeedsFreshDwell = false;

        if (Visibility != RailVisibility.Visible || Docked)
        {
            Mark();
            return;
        }

        if (Panel == RailPanel.Actions || Panel == RailPanel.Details)
        {
            Mark();
            return;
        }

        if (Panel == RailPanel.HoverCard)
        {
            if (!PointerInCard)
            {
                CloseDeadline = now + Math.Max(CardCloseDelayMs, 0);
            }

            Mark();
            return;
        }

        ArmAfterLeave(now);
        Mark();
    }

    /// <summary>Records that the pointer entered one of the strip's readings.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <param name="item">The reading.</param>
    /// <remarks>
    /// The card needs a short dwell, a bare strip has none and an open panel owns the
    /// pointer's attention. A scroll in progress arms nothing: the row under the pointer is
    /// still moving, and the card that belonged to it has already closed.
    /// </remarks>
    public void EnterGauge(long now, RailItem item)
    {
        if (Visibility != RailVisibility.Visible)
        {
            return;
        }

        PointerInStrip = true;
        AutoHideDeadline = null;
        HoveredItem = item;

        if (Panel != RailPanel.None || Scrolling)
        {
            Mark();
            return;
        }

        NeedsFreshDwell = false;
        DwellDeadline = now + Math.Max(GaugeDwellMs, 0);

        Mark();
    }

    /// <summary>Records that the pointer left the reading it was over.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void LeaveGauge(long now)
    {
        HoveredItem = null;
        DwellDeadline = null;
        NeedsFreshDwell = false;

        if (Panel == RailPanel.HoverCard && !PointerInCard)
        {
            CloseDeadline = now + Math.Max(CardCloseDelayMs, 0);
        }

        Mark();
    }

    /// <summary>Opens the card for the reading the pointer has rested on.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when a card should be shown.</returns>
    public bool OpenCard(long now)
    {
        if (Visibility != RailVisibility.Visible
            || Panel != RailPanel.None
            || Scrolling
            || HoveredItem is not { } item)
        {
            return false;
        }

        Panel = RailPanel.HoverCard;
        PanelItem = item;
        DwellDeadline = null;
        CloseDeadline = null;
        AutoHideDeadline = null;

        Mark();

        return true;
    }

    /// <summary>Records that the pointer entered the open card.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void EnterCard(long now)
    {
        PointerInCard = true;
        CloseDeadline = null;
        AutoHideDeadline = null;

        Mark();
    }

    /// <summary>Records that the pointer left the open card.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void LeaveCard(long now)
    {
        PointerInCard = false;

        if (Panel == RailPanel.HoverCard)
        {
            CloseDeadline = now + Math.Max(CardCloseDelayMs, 0);
        }

        Mark();
    }

    /// <summary>Opens the actions bubble from the tab, or closes it.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when the actions bubble is now open.</returns>
    public bool ToggleActions(long now)
    {
        if (Visibility != RailVisibility.Visible)
        {
            return false;
        }

        if (Panel == RailPanel.Actions)
        {
            CloseActions(now);
            return false;
        }

        Panel = RailPanel.Actions;
        PanelItem = null;
        HoveredItem = null;
        DwellDeadline = null;
        CloseDeadline = null;
        AutoHideDeadline = null;

        Mark();

        return true;
    }

    /// <summary>Records that the pointer entered the tab or the actions bubble.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void EnterActions(long now)
    {
        PointerInActions = true;
        CloseDeadline = null;
        AutoHideDeadline = null;

        Mark();
    }

    /// <summary>Records that the pointer left the tab and the actions bubble.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void LeaveActions(long now)
    {
        PointerInActions = false;

        if (Panel == RailPanel.Actions)
        {
            CloseDeadline = now + Math.Max(ActionsCloseDelayMs, 0);
        }

        Mark();
    }

    /// <summary>Closes the actions bubble.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void CloseActions(long now)
    {
        if (Panel != RailPanel.Actions)
        {
            return;
        }

        Panel = RailPanel.None;
        PanelItem = null;
        CloseDeadline = null;

        if (!PointerInActions)
        {
            ArmAfterLeave(now);
        }

        Mark();
    }

    /// <summary>Opens the details panel for the reading the card is showing.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <param name="item">The reading to keep showing.</param>
    /// <returns>True when the panel is open.</returns>
    public bool OpenDetails(long now, RailItem item)
    {
        if (Visibility != RailVisibility.Visible || Docked)
        {
            return false;
        }

        Panel = RailPanel.Details;
        PanelItem = item;
        HoveredItem = null;
        DwellDeadline = null;
        CloseDeadline = null;
        AutoHideDeadline = null;
        PointerInCard = false;

        Mark();

        return true;
    }

    /// <summary>Closes the details panel.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    public void CloseDetails(long now)
    {
        if (Panel != RailPanel.Details)
        {
            return;
        }

        Panel = RailPanel.None;
        PanelItem = null;
        NeedsFreshDwell = true;

        if (!PointerInStrip && !PointerInActions)
        {
            ArmAfterLeave(now);
        }

        Mark();
    }

    /// <summary>Records that a scroll gesture started.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <remarks>
    /// A card belongs to a row that is about to move. It closes at once, and no card opens
    /// until the strip has settled and the pointer has rested again.
    /// </remarks>
    public void ScrollStarted(long now)
    {
        if (Scrolling)
        {
            return;
        }

        Scrolling = true;
        DwellDeadline = null;
        CloseDeadline = null;
        AutoHideDeadline = null;

        if (Panel == RailPanel.HoverCard)
        {
            Panel = RailPanel.None;
            PanelItem = null;
        }

        NeedsFreshDwell = true;

        Mark();
    }

    /// <summary>Records that the strip has settled after a scroll.</summary>
    /// <remarks>
    /// The window hit-tests the pointer afresh; only an entry reported after this point
    /// starts a dwell.
    /// </remarks>
    public void ScrollSettled()
    {
        if (!Scrolling)
        {
            return;
        }

        Scrolling = false;

        Mark();
    }

    /// <summary>Records that a cleanup started from the rail is running.</summary>
    /// <param name="running">Whether it is running.</param>
    /// <param name="now">The monotonic millisecond count.</param>
    public void SetCleaning(bool running, long now)
    {
        Cleaning = running;

        if (!running && !Docked && Visibility == RailVisibility.Visible
            && !PointerInStrip && !PointerInCard && !PointerInActions
            && Panel == RailPanel.None)
        {
            ArmAfterLeave(now);
        }

        Mark();
    }

    /// <summary>Hides every surface because the program in front must not be covered.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when the rail was visible or showing its handle before this call.</returns>
    public bool Suppress(long now)
    {
        if (Visibility == RailVisibility.Obscured)
        {
            return false;
        }

        _resumeAfterSuppression = Visibility == RailVisibility.Handle
            ? RailVisibility.Handle
            : RailVisibility.Visible;
        _resumeHandleRequiresReentry = PointerInHandle;

        Visibility = RailVisibility.Obscured;
        Panel = RailPanel.None;
        PanelItem = null;
        HoveredItem = null;
        PointerInStrip = false;
        PointerInCard = false;
        PointerInActions = false;
        Dragging = false;
        Scrolling = false;
        NeedsFreshDwell = false;
        _pressing = false;
        _requireHandleReentry = false;
        ClearDeadlines();
        Mark();

        return true;
    }

    /// <summary>Lifts a suppression and restores what was shown before it.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when the rail came back.</returns>
    public bool Resume(long now)
    {
        if (Visibility != RailVisibility.Obscured)
        {
            return false;
        }

        Visibility = _resumeAfterSuppression;
        PointerInHandle = false;
        PointerInStrip = false;
        _requireHandleReentry =
            Visibility == RailVisibility.Handle && _resumeHandleRequiresReentry;

        ClearDeadlines();

        if (Visibility == RailVisibility.Visible)
        {
            WantsSample = true;
        }

        Mark();

        return true;
    }

    /// <summary>Whether the rail is hiding everything because of the policy in front.</summary>
    public bool IsSuppressed => Visibility == RailVisibility.Obscured;

    /// <summary>Whether the strip shows its Hide button right now.</summary>
    /// <remarks>
    /// A reserved strip has no retreat, so it has no Hide button either. The saved switch
    /// stays as the user set it and decides what a floating rail shows.
    /// </remarks>
    public bool HidesWithButton => !Docked;

    /// <summary>Applies every deadline that has passed.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    /// <returns>True when anything changed.</returns>
    /// <remarks>
    /// The window calls this from one timer. Each deadline is re-checked against the state it
    /// belongs to: a reveal that was cancelled after its time arrived must not fire because a
    /// queued tick ran late.
    /// </remarks>
    public bool Advance(long now)
    {
        var changed = false;

        if (RevealDeadline is { } reveal)
        {
            if (now < reveal)
            {
                // Still waiting.
            }
            else if (Visibility != RailVisibility.Handle || Docked || _requireHandleReentry || !PointerInHandle)
            {
                RevealDeadline = null;
                changed = true;
            }
            else
            {
                Reveal(now);
                changed = true;
            }
        }

        if (DwellDeadline is { } dwell)
        {
            if (now < dwell)
            {
                // Still waiting.
            }
            else
            {
                DwellDeadline = null;

                if (OpenCard(now))
                {
                    changed = true;
                }
            }
        }

        if (CloseDeadline is { } close)
        {
            if (now < close)
            {
                // Still waiting.
            }
            else
            {
                CloseDeadline = null;

                if (Panel == RailPanel.HoverCard)
                {
                    Panel = RailPanel.None;
                    PanelItem = null;
                    NeedsFreshDwell = true;
                    changed = true;

                    if (!PointerInStrip && !PointerInCard && !PointerInActions)
                    {
                        ArmAfterLeave(now);
                    }
                }
                else if (Panel == RailPanel.Actions && !PointerInActions)
                {
                    Panel = RailPanel.None;
                    changed = true;

                    if (!PointerInStrip)
                    {
                        ArmAfterLeave(now);
                    }
                }
                else
                {
                    changed = true;
                }
            }
        }

        if (AutoHideDeadline is { } hide)
        {
            if (now < hide)
            {
                // Still waiting.
            }
            else
            {
                AutoHideDeadline = null;

                if (CanAutoHide)
                {
                    if (Hide(now))
                    {
                        changed = true;
                    }
                }
            }
        }

        return changed;
    }

    /// <summary>Whether the rail may hide itself at this moment.</summary>
    private bool CanAutoHide =>
        AutoHideEnabled
        && !Docked
        && Visibility == RailVisibility.Visible
        && !PointerInStrip
        && !PointerInCard
        && !PointerInActions
        && !Dragging
        && !Scrolling
        && !Cleaning
        && Panel == RailPanel.None;

    /// <summary>Arms the auto-hide wait if the rail is allowed to retreat right now.</summary>
    /// <param name="now">The monotonic millisecond count.</param>
    private void ArmAfterLeave(long now)
    {
        if (CanAutoHide)
        {
            AutoHideDeadline = now + Math.Max(AutoHideDelayMs, 0);
            Mark();
        }
    }

    private void ClosePanels()
    {
        Panel = RailPanel.None;
        PanelItem = null;
        DwellDeadline = null;
        CloseDeadline = null;
    }

    private void ClearDeadlines()
    {
        RevealDeadline = null;
        AutoHideDeadline = null;
        CloseDeadline = null;
        DwellDeadline = null;
    }

    private void Mark() => HasChanged = true;
}
