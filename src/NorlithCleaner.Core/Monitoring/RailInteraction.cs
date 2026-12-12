namespace NorlithCleaner.Core.Monitoring;

/// <summary>How much of the rail is open.</summary>
public enum RailSurface
{
    /// <summary>Just the strip.</summary>
    Collapsed,

    /// <summary>The strip and one detail card.</summary>
    Expanded,

    /// <summary>The control sheet.</summary>
    Sheet,
}

/// <summary>
/// Tracks what the pointer and the mouse buttons have done to the rail.
/// </summary>
/// <remarks>
/// <para>
/// This is the whole of the rail's interaction as a value, kept apart from any window: the
/// rule that moving from a gauge into its card does not close it is the one that makes the
/// rail feel finished, and it is worth being able to test it without a screen.
/// </para>
/// <para>
/// Time is not part of this type. The window waits before collapsing and calls
/// <see cref="Collapse"/> when the pointer has genuinely gone; the state here changes only
/// when something actually happened.
/// </para>
/// </remarks>
public sealed class RailInteraction
{
    private int _gaugeCount;
    private bool _onGauge;
    private bool _onCard;

    /// <summary>How much of the rail is open.</summary>
    public RailSurface Surface { get; private set; }

    /// <summary>Which gauge's card is open, or null when none is.</summary>
    public int? HoveredGauge { get; private set; }

    /// <summary>Whether the pointer has left everything and the rail may close.</summary>
    /// <remarks>
    /// The window turns this into a delayed collapse, so crossing the gap between a gauge
    /// and its card is not a departure.
    /// </remarks>
    public bool ShouldCollapse =>
        Surface == RailSurface.Expanded && !_onGauge && !_onCard;

    /// <summary>Opens a gauge's card.</summary>
    /// <param name="index">The gauge, counting from zero.</param>
    /// <param name="gaugeCount">How many gauges the rail shows.</param>
    /// <remarks>
    /// A sheet stays open over a card: the user asked for it, and a pointer passing over a
    /// gauge on the way is not a request to close it.
    /// </remarks>
    public void PointerEnteredGauge(int index, int gaugeCount)
    {
        _gaugeCount = Math.Max(gaugeCount, 0);
        _onGauge = true;

        // The gauge and its card are two regions, never both: moving from one to the other
        // is one departure and one arrival, and the arrival is what keeps the card open.
        _onCard = false;

        if (index < 0 || index >= _gaugeCount || Surface == RailSurface.Sheet)
        {
            return;
        }

        HoveredGauge = index;
        Surface = RailSurface.Expanded;
    }

    /// <summary>Whether the pointer is over a gauge right now.</summary>
    /// <remarks>
    /// A card that opens after a delay has to know the pointer is still there. The hovered
    /// gauge stays recorded until the rail collapses, so it cannot answer that on its own.
    /// </remarks>
    public bool IsOnGauge => _onGauge;

    /// <summary>Records that the pointer left the gauge it was on.</summary>
    public void PointerLeftGauge() => _onGauge = false;

    /// <summary>Records that the pointer is over the open card.</summary>
    public void PointerEnteredCard()
    {
        _onCard = true;
        _onGauge = false;
    }

    /// <summary>Records that the pointer left the open card.</summary>
    public void PointerLeftCard() => _onCard = false;

    /// <summary>Opens the control sheet from the chevron.</summary>
    public void ChevronClicked()
    {
        Surface = RailSurface.Sheet;
        _onGauge = false;
        _onCard = false;
    }

    /// <summary>Closes the sheet, returning to whatever was open underneath.</summary>
    public void Dismissed()
    {
        if (Surface != RailSurface.Sheet)
        {
            return;
        }

        Surface = HoveredGauge.HasValue ? RailSurface.Expanded : RailSurface.Collapsed;
    }

    /// <summary>Closes everything.</summary>
    public void Collapse()
    {
        Surface = RailSurface.Collapsed;
        HoveredGauge = null;
        _onGauge = false;
        _onCard = false;
    }
}
