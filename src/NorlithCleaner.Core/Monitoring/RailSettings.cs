namespace NorlithCleaner.Core.Monitoring;

/// <summary>Which edge of the monitor the rail is attached to.</summary>
public enum RailEdge
{
    /// <summary>The left edge; the rail grows towards the middle of the screen.</summary>
    Left,

    /// <summary>The top edge; the rail lies across the top of the screen.</summary>
    Top,

    /// <summary>The right edge; the rail grows towards the middle of the screen.</summary>
    Right,
}

/// <summary>How the rail shares the screen with other windows.</summary>
public enum RailMode
{
    /// <summary>The rail floats above other windows without moving them.</summary>
    Overlay,

    /// <summary>The rail reserves its own strip of the screen, so other windows stay clear of it.</summary>
    Dock,
}

/// <summary>
/// Everything the program remembers about the rail.
/// </summary>
/// <remarks>
/// <para>
/// These settings say where the rail sits, how opaque it is drawn and which programs keep
/// it out of the way. They are read from the same file as the rest of the program's
/// settings, so a hand-edited file can hold any value at all.
/// </para>
/// <para>
/// A value that came from disk or from the interface is passed through
/// <see cref="Sanitized"/> before it is used: an opacity below the readable floor, an edge
/// this version does not draw, or an exclusion list long enough to be a mistake would
/// otherwise reach the window unchanged.
/// </para>
/// </remarks>
public sealed record RailSettings
{
    private const int MinimumOpacityPercent = 60;
    private const int MaximumOpacityPercent = 100;
    private const int MaximumExcludedApps = 100;
    private const int MaximumExcludedAppLength = 260;

    /// <summary>Whether the rail is shown at all.</summary>
    /// <remarks>
    /// Off by default. The rail is an extra surface over the desktop, so it is not turned
    /// on for someone who has not asked for it.
    /// </remarks>
    public bool Enabled { get; init; }

    /// <summary>Whether the rail slides out of the way when the pointer leaves it.</summary>
    public bool AutoHide { get; init; }

    /// <summary>Which edge of the monitor the rail is attached to.</summary>
    public RailEdge Edge { get; init; } = RailEdge.Right;

    /// <summary>Whether the rail floats above other windows or reserves its own strip.</summary>
    public RailMode Mode { get; init; } = RailMode.Overlay;

    /// <summary>
    /// Whether a side rail runs the full height of the screen instead of hugging its gauges.
    /// </summary>
    public bool FullEdge { get; init; }

    /// <summary>Whether the rail hides while a fullscreen window is in front.</summary>
    /// <remarks>
    /// On by default. A rail that covers a game or a video is in the way, and only a
    /// deliberate setting should allow it.
    /// </remarks>
    public bool HideInFullscreen { get; init; } = true;

    /// <summary>How opaque the rail is drawn, as a percentage.</summary>
    public int OpacityPercent { get; init; } = 100;

    /// <summary>
    /// The display the rail was last placed on, or null for the primary display.
    /// </summary>
    public string? DisplayDeviceName { get; init; }

    /// <summary>
    /// Programs that hide the rail while they are in front, written as file names.
    /// </summary>
    public IReadOnlyList<string> ExcludedApps { get; init; } = [];

    /// <summary>The settings a rail starts with, which is off.</summary>
    public static RailSettings Default { get; } = new() { HideInFullscreen = true };

    /// <summary>
    /// Whether the rail may step out of the way at all.
    /// </summary>
    /// <remarks>
    /// A reserved strip is part of the desktop: hiding it while another program is in front
    /// would leave the desktop reflowed around a window nobody can see, so dock mode allows
    /// neither the shrink to a thin strip nor the fullscreen retreat. The stored switches are
    /// left as the user set them, so returning to floating restores their choice instead of
    /// silently clearing it.
    /// </remarks>
    public bool RetreatsAllowed => Mode == RailMode.Overlay;

    /// <summary>
    /// Returns a copy in which every value is usable.
    /// </summary>
    /// <returns>A copy that differs from this one only where a value had to be corrected.</returns>
    /// <remarks>
    /// <para>
    /// Opacity is clamped to 60 to 100 percent: below that the rail stops being readable
    /// and becomes a smudge over whatever is behind it.
    /// </para>
    /// <para>
    /// An edge or mode outside the declared values becomes the default, so a file written
    /// by a version that knew more values than this one still opens.
    /// </para>
    /// <para>
    /// Exclusions are trimmed, blank ones are dropped, and duplicates are removed ignoring
    /// case while the first spelling is kept. An entry is otherwise kept as written,
    /// including its .exe suffix. At most 100 entries are kept, each cut at 260 characters,
    /// because a longer list or a longer name is a mistake rather than a setting. The list
    /// that comes back is a new one, never the caller's.
    /// </para>
    /// <para>
    /// A reserved rail keeps its strip, but that rule is applied where the rail is used, not
    /// here: the stored retreat switches are kept as the user set them so switching back to
    /// floating restores them. <see cref="RetreatsAllowed"/> is the answer for the caller.
    /// </para>
    /// </remarks>
    public RailSettings Sanitized()
    {
        var exclusions = new List<string>();

        foreach (var app in ExcludedApps ?? [])
        {
            if (string.IsNullOrWhiteSpace(app))
            {
                continue;
            }

            var trimmed = app.Trim();

            if (trimmed.Length > MaximumExcludedAppLength)
            {
                trimmed = trimmed[..MaximumExcludedAppLength];
            }

            if (!exclusions.Contains(trimmed, StringComparer.OrdinalIgnoreCase))
            {
                exclusions.Add(trimmed);
            }

            if (exclusions.Count == MaximumExcludedApps)
            {
                break;
            }
        }

        var mode = Enum.IsDefined(Mode) ? Mode : RailMode.Overlay;

        return this with
        {
            OpacityPercent = Math.Clamp(
                OpacityPercent,
                MinimumOpacityPercent,
                MaximumOpacityPercent),
            Edge = Enum.IsDefined(Edge) ? Edge : RailEdge.Right,
            Mode = mode,
            DisplayDeviceName = string.IsNullOrWhiteSpace(DisplayDeviceName)
                ? null
                : DisplayDeviceName.Trim(),
            ExcludedApps = exclusions,
        };
    }
}
