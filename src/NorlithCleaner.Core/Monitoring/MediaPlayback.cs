namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// What the machine's current media session is doing.
/// </summary>
/// <remarks>
/// This is the rail's own copy of the state. The Windows media type lives in the platform
/// assembly, and Core must not reference it, so the platform layer hands over the name and
/// <see cref="MediaPlaybackMapping"/> turns it into this value.
/// </remarks>
public enum MediaPlayback
{
    /// <summary>There is no session, or the state is not one of the known ones.</summary>
    None,

    /// <summary>The session has closed.</summary>
    Closed,

    /// <summary>The session is paused.</summary>
    Paused,

    /// <summary>The session is playing.</summary>
    Playing,
}

/// <summary>
/// Turns the platform's playback status name into <see cref="MediaPlayback"/>.
/// </summary>
/// <remarks>
/// The name is compared case-insensitively so the exact casing the platform prints cannot
/// decide whether playback is shown. Anything unrecognised, including a missing name, becomes
/// <see cref="MediaPlayback.None"/> so an unexpected value cannot be mistaken for playback.
/// </remarks>
public static class MediaPlaybackMapping
{
    /// <summary>Maps one platform status name to a playback state.</summary>
    /// <param name="playbackStatus">
    /// The platform's name for the state, or null when there is no session to ask.
    /// </param>
    /// <returns>The matching state, or <see cref="MediaPlayback.None"/> when it is not recognised.</returns>
    public static MediaPlayback From(string? playbackStatus)
    {
        if (string.Equals(playbackStatus, "Playing", StringComparison.OrdinalIgnoreCase))
        {
            return MediaPlayback.Playing;
        }

        if (string.Equals(playbackStatus, "Paused", StringComparison.OrdinalIgnoreCase))
        {
            return MediaPlayback.Paused;
        }

        if (string.Equals(playbackStatus, "Closed", StringComparison.OrdinalIgnoreCase))
        {
            return MediaPlayback.Closed;
        }

        return MediaPlayback.None;
    }
}
