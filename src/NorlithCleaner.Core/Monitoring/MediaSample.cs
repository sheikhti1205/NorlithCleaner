namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// One reading of the machine's current media session.
/// </summary>
/// <remarks>
/// <para>
/// The sample is immutable and compares by value, so the rail can skip a redraw when nothing
/// has changed since the last reading.
/// </para>
/// <para>
/// Everything but <see cref="HasSession"/>, <see cref="State"/> and <see cref="CapturedAt"/>
/// is nullable because a session can exist before it has a title, a length or a picture. The
/// artwork is carried as the image bytes the platform encoded, and it compares by
/// reference like any other array: two separately read copies of the same picture are not
/// equal, which is what a redraw wants.
/// </para>
/// </remarks>
/// <param name="HasSession">Whether Windows reports a media session at all.</param>
/// <param name="Title">The track title, or null when the session does not carry one.</param>
/// <param name="Artist">The artist, or null when the session does not carry one.</param>
/// <param name="AlbumTitle">The album, or null when the session does not carry one.</param>
/// <param name="State">What the session is doing.</param>
/// <param name="Position">How far into the track the session is, or null when unknown.</param>
/// <param name="Duration">The track's length, or null when unknown.</param>
/// <param name="Artwork">The encoded album artwork, or null when there is none.</param>
/// <param name="CapturedAt">When this reading was taken.</param>
public sealed record MediaSample(
    bool HasSession,
    string? Title,
    string? Artist,
    string? AlbumTitle,
    MediaPlayback State,
    TimeSpan? Position,
    TimeSpan? Duration,
    byte[]? Artwork,
    DateTimeOffset CapturedAt)
{
    /// <summary>
    /// The reading that says nothing is playing.
    /// </summary>
    /// <remarks>
    /// It is the value to publish before the first reading lands and after the last session
    /// closes, so the rail always has something to draw and never has to hold a null sample.
    /// </remarks>
    public static MediaSample Absent { get; } = new(
        HasSession: false,
        Title: null,
        Artist: null,
        AlbumTitle: null,
        State: MediaPlayback.None,
        Position: null,
        Duration: null,
        Artwork: null,
        CapturedAt: DateTimeOffset.UnixEpoch);
}
