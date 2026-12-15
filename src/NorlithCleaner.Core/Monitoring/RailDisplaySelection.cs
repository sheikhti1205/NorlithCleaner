namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Picks which monitor the rail should be placed on.
/// </summary>
/// <remarks>
/// The monitor list is in the order the system reports it, with the primary display first,
/// so falling back to the first entry is the same as falling back to the primary display.
/// </remarks>
public static class RailDisplaySelection
{
    /// <summary>
    /// Returns the index of the monitor whose device name matches
    /// <paramref name="storedDeviceName"/>.
    /// </summary>
    /// <param name="monitors">The connected monitors, primary display first.</param>
    /// <param name="storedDeviceName">
    /// The device name remembered in the settings, or null for "no choice was made".
    /// </param>
    /// <returns>
    /// The matching index, or 0 when nothing matches, the name is null or the list is empty.
    /// </returns>
    /// <remarks>
    /// The name is matched ignoring case because Windows does not promise to keep the case
    /// of a device name between boots. A display that has been unplugged since the choice
    /// was saved is not an error: the rail opens on the primary display instead of on a
    /// monitor that is no longer there.
    /// </remarks>
    public static int SelectIndex(
        IReadOnlyList<RailMonitorArea> monitors,
        string? storedDeviceName)
    {
        if (monitors is null || monitors.Count == 0)
        {
            return 0;
        }

        if (string.IsNullOrEmpty(storedDeviceName))
        {
            return 0;
        }

        for (var index = 0; index < monitors.Count; index++)
        {
            if (string.Equals(
                monitors[index].DeviceName,
                storedDeviceName,
                StringComparison.OrdinalIgnoreCase))
            {
                return index;
            }
        }

        return 0;
    }
}
