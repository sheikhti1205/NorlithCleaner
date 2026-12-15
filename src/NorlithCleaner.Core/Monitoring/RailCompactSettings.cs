namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Everything about the side rail's size, order, position and timing.
/// </summary>
/// <remarks>
/// <para>
/// Kept apart from <see cref="RailSettings"/> so a value that only moves the rail along its
/// edge does not have to be told apart from one that changes the monitor it lives on. The
/// settings the rail has always had stay where they were, and these sit beside them.
/// </para>
/// <para>
/// A value from the file or from Settings goes through <see cref="Sanitized"/> before it is
/// used. The limits below are the contract: a rail that remembered a visible count of forty
/// would draw a strip taller than the screen, and a reveal delay of a day would look broken
/// rather than slow.
/// </para>
/// <para>
/// Order and enabled items are lists of <see cref="RailItem"/>, never of indices. A saved
/// file therefore still means the same readings after a version that adds a reading to the
/// middle of the default order.
/// </para>
/// </remarks>
public sealed record RailCompactSettings
{
    /// <summary>The fewest readings a strip may show.</summary>
    public const int MinimumVisibleItemCount = 1;

    /// <summary>The most readings a strip may show at once.</summary>
    public const int MaximumVisibleItemCount = 3;

    /// <summary>The top of the rail's vertical travel.</summary>
    public const int MinimumPositionPercent = 0;

    /// <summary>The bottom of the rail's vertical travel.</summary>
    public const int MaximumPositionPercent = 100;

    /// <summary>The narrowest hidden handle, in DIPs.</summary>
    public const int MinimumHandleWidthDips = 10;

    /// <summary>The widest hidden handle, in DIPs.</summary>
    public const int MaximumHandleWidthDips = 24;

    /// <summary>The shortest hidden handle, in DIPs.</summary>
    public const int MinimumHandleHeightDips = 28;

    /// <summary>The tallest hidden handle, in DIPs.</summary>
    public const int MaximumHandleHeightDips = 56;

    /// <summary>The shortest wait before a hovered handle reveals the rail, in milliseconds.</summary>
    public const int MinimumRevealDelayMs = 500;

    /// <summary>The longest wait before a hovered handle reveals the rail, in milliseconds.</summary>
    public const int MaximumRevealDelayMs = 10_000;

    /// <summary>The shortest wait before the rail hides itself, in milliseconds.</summary>
    public const int MinimumAutoHideDelayMs = 0;

    /// <summary>The longest wait before the rail hides itself, in milliseconds.</summary>
    public const int MaximumAutoHideDelayMs = 10_000;

    /// <summary>The shortest grace a pointer gets to cross into an open card, in milliseconds.</summary>
    public const int MinimumCardCloseDelayMs = 200;

    /// <summary>The longest grace a pointer gets to cross into an open card, in milliseconds.</summary>
    public const int MaximumCardCloseDelayMs = 2_000;

    private static readonly RailItem[] DefaultOrder =
    [
        RailItem.Cpu,
        RailItem.Gpu,
        RailItem.Memory,
        RailItem.Disk,
        RailItem.Battery,
    ];

    /// <summary>How much room one reading takes.</summary>
    public RailDensity Density { get; init; } = RailDensity.Compact;

    /// <summary>How many readings the strip shows at once, before any scrolling.</summary>
    public int VisibleItemCount { get; init; } = 3;

    /// <summary>The readings from top to bottom, as saved.</summary>
    public IReadOnlyList<RailItem> Order { get; init; } = DefaultOrder;

    /// <summary>Which readings are turned on.</summary>
    public IReadOnlyList<RailItem> EnabledItems { get; init; } = DefaultOrder;

    /// <summary>Where the rail sits along its edge, from 0 at the top to 100 at the bottom.</summary>
    public int PositionPercent { get; init; } = 50;

    /// <summary>How wide the hidden handle is, in DIPs.</summary>
    public int HandleWidthDips { get; init; } = 14;

    /// <summary>How tall the hidden handle is, in DIPs.</summary>
    public int HandleHeightDips { get; init; } = 36;

    /// <summary>How long the pointer must rest on the handle before the rail appears.</summary>
    public int RevealDelayMs { get; init; } = 3_000;

    /// <summary>How long the rail waits after the pointer leaves before it hides itself.</summary>
    public int AutoHideDelayMs { get; init; } = 4_000;

    /// <summary>How long an open card survives a pointer that has left it.</summary>
    public int CardCloseDelayMs { get; init; } = 400;

    /// <summary>Whether the small hide button is shown under the strip.</summary>
    public bool ShowHideButton { get; init; } = true;

    /// <summary>The readings in default order, which is also the order an empty list becomes.</summary>
    public static IReadOnlyList<RailItem> DefaultItems => DefaultOrder;

    /// <summary>The size, order and timing a rail starts with.</summary>
    public static RailCompactSettings Default { get; } = new();

    /// <summary>
    /// Returns a copy in which every value is usable.
    /// </summary>
    /// <returns>A copy that differs from this one only where a value had to be corrected.</returns>
    /// <remarks>
    /// <para>
    /// A size outside the declared values becomes <see cref="RailDensity.Compact"/>, so a
    /// file written by a version that knew more sizes still opens.
    /// </para>
    /// <para>
    /// The order keeps the first spelling of each reading and then gains every reading it
    /// did not name, in default order, so the list is always complete and never has a
    /// duplicate. A reading missing from the order is not the same statement as a reading
    /// turned off: the first means "not mentioned", the second means "do not show".
    /// </para>
    /// <para>
    /// The enabled list is kept as a set. A rail with nothing but a battery has nothing to
    /// say on a desktop and a battery alone is not a reason to put a strip on the screen, so
    /// memory is turned on for such a list. That is the one repair this method makes.
    /// </para>
    /// <para>
    /// Both lists that come back are new ones, never the caller's.
    /// </para>
    /// </remarks>
    public RailCompactSettings Sanitized()
    {
        return this with
        {
            Density = Enum.IsDefined(Density) ? Density : RailDensity.Compact,
            VisibleItemCount = Math.Clamp(
                VisibleItemCount,
                MinimumVisibleItemCount,
                MaximumVisibleItemCount),
            Order = NormalizeOrder(Order),
            EnabledItems = NormalizeEnabled(EnabledItems),
            PositionPercent = Math.Clamp(
                PositionPercent,
                MinimumPositionPercent,
                MaximumPositionPercent),
            HandleWidthDips = Math.Clamp(
                HandleWidthDips,
                MinimumHandleWidthDips,
                MaximumHandleWidthDips),
            HandleHeightDips = Math.Clamp(
                HandleHeightDips,
                MinimumHandleHeightDips,
                MaximumHandleHeightDips),
            RevealDelayMs = Math.Clamp(
                RevealDelayMs,
                MinimumRevealDelayMs,
                MaximumRevealDelayMs),
            AutoHideDelayMs = Math.Clamp(
                AutoHideDelayMs,
                MinimumAutoHideDelayMs,
                MaximumAutoHideDelayMs),
            CardCloseDelayMs = Math.Clamp(
                CardCloseDelayMs,
                MinimumCardCloseDelayMs,
                MaximumCardCloseDelayMs),
        };
    }

    /// <summary>
    /// The readings the strip can show, in order, with a battery that is not there left out.
    /// </summary>
    /// <param name="batteryPresent">Whether the machine reported a battery in its last reading.</param>
    /// <returns>The enabled readings, copied.</returns>
    /// <remarks>
    /// A missing battery is not a failure to read one: a desktop has none, and a strip with a
    /// permanently empty battery row would be a strip with a permanent hole in it. A reading
    /// whose counters failed stays, because that absence is temporary and the row is where
    /// the explanation goes.
    /// </remarks>
    public IReadOnlyList<RailItem> GetEligibleItems(bool batteryPresent)
    {
        var enabled = EnabledItems ?? [];
        var eligible = new List<RailItem>();

        foreach (var item in Order ?? [])
        {
            if (!enabled.Contains(item))
            {
                continue;
            }

            if (item == RailItem.Battery && !batteryPresent)
            {
                continue;
            }

            eligible.Add(item);
        }

        return eligible;
    }

    /// <summary>Whether a reading keeps the rail on a machine that has no battery.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>True for every reading a desktop can show.</returns>
    /// <remarks>
    /// A strip of one battery reading has nothing to say on a machine without one, so at least
    /// one of these has to stay on. The settings page refuses to turn the last one off, and
    /// <see cref="Sanitized"/> repairs a file that already did.
    /// </remarks>
    public static bool IsRequired(RailItem item) =>
        item is RailItem.Cpu or RailItem.Gpu or RailItem.Memory or RailItem.Disk;

    /// <summary>Turns one reading on.</summary>
    /// <param name="item">The reading to turn on.</param>
    /// <returns>These settings with the reading on, or these settings when it already is.</returns>
    public RailCompactSettings WithItem(RailItem item) =>
        EnabledItems.Contains(item)
            ? this
            : this with { EnabledItems = [.. EnabledItems, item] };

    /// <summary>Turns one reading off, unless it is the last one a desktop can show.</summary>
    /// <param name="item">The reading to turn off.</param>
    /// <returns>
    /// These settings with the reading off, or these settings unchanged when the reading has
    /// to stay on.
    /// </returns>
    /// <remarks>
    /// Turning the last required reading off would leave a strip whose only row is a battery,
    /// which says nothing on a machine without one. Returning the settings unchanged rather
    /// than a repaired copy keeps the decision and the reason in one place: a caller that gets
    /// the reading back still enabled can say why, and a caller that does not know the rule
    /// cannot save a strip with nothing to show.
    /// </remarks>
    public RailCompactSettings WithoutItem(RailItem item)
    {
        if (!EnabledItems.Contains(item))
        {
            return this;
        }

        var kept = EnabledItems.Where(other => other != item).ToList();

        return kept.Exists(IsRequired)
            ? this with { EnabledItems = kept }
            : this;
    }

    /// <summary>Moves one reading up or down the saved order.</summary>
    /// <param name="item">The reading to move.</param>
    /// <param name="delta">Negative to move it towards the top, positive towards the bottom.</param>
    /// <returns>The settings with the order changed, or these settings when it cannot move.</returns>
    /// <remarks>
    /// One place at a time: a reading at either end stays where it is, so a settings page can
    /// offer the same two buttons for every row and let the edges refuse for themselves.
    /// </remarks>
    public RailCompactSettings Moved(RailItem item, int delta)
    {
        var order = Order.ToList();
        var index = order.IndexOf(item);
        var target = index + delta;

        if (index < 0 || delta == 0 || target < 0 || target >= order.Count)
        {
            return this;
        }

        (order[index], order[target]) = (order[target], order[index]);

        return this with { Order = order };
    }

    private static RailItem[] NormalizeOrder(IReadOnlyList<RailItem>? items)
    {
        var kept = new List<RailItem>(DefaultOrder.Length);

        foreach (var item in items ?? [])
        {
            if (Enum.IsDefined(item) && !kept.Contains(item))
            {
                kept.Add(item);
            }
        }

        foreach (var item in DefaultOrder)
        {
            if (!kept.Contains(item))
            {
                kept.Add(item);
            }
        }

        return [.. kept];
    }

    private static RailItem[] NormalizeEnabled(IReadOnlyList<RailItem>? items)
    {
        var kept = new List<RailItem>();

        foreach (var item in items ?? [])
        {
            if (Enum.IsDefined(item) && !kept.Contains(item))
            {
                kept.Add(item);
            }
        }

        if (!kept.Exists(IsRequired))
        {
            kept.Add(RailItem.Memory);
        }

        return [.. kept];
    }
}
