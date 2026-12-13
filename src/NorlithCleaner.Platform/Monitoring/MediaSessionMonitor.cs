using System.Runtime.InteropServices.WindowsRuntime;
using NorlithCleaner.Core.Monitoring;
using Windows.Foundation;
using Windows.Media.Control;
using Windows.Storage.Streams;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Reads and controls whatever is playing on the machine.
/// </summary>
/// <remarks>
/// <para>
/// Windows keeps one media session per program that asks to be shown on the volume flyout,
/// and this reads the current one. The same interface carries the controls, so play, pause
/// and skip act on the real player rather than on a copy of its state.
/// </para>
/// <para>
/// Everything here is written to fail quietly. A machine with no session, a player that
/// refuses a command, and a runtime that will not activate the type at all are three ordinary
/// states, and the rail simply does not show the button for them; none of them is an error
/// the user should see, and none of them may break the rail.
/// </para>
/// </remarks>
public sealed class MediaSessionMonitor : IDisposable
{
    private const int MaximumArtworkBytes = 512 * 1024;

    private GlobalSystemMediaTransportControlsSessionManager? _manager;
    private readonly Lock _gate = new();
    private bool _activationFailed;
    private bool _disposed;

    /// <summary>Raised when the current session or its state changes.</summary>
    public event EventHandler? Changed;

    /// <summary>Whether a media session is playing, paused or closed right now.</summary>
    /// <returns>The reading. Never null.</returns>
    public async Task<MediaSample> ReadAsync()
    {
        if (_disposed)
        {
            return MediaSample.Absent;
        }

        var manager = await GetManagerAsync().ConfigureAwait(false);

        if (manager is null)
        {
            return MediaSample.Absent;
        }

        GlobalSystemMediaTransportControlsSession? session;

        try
        {
            session = manager.GetCurrentSession();
        }
        catch (Exception exception) when (IsOrdinary(exception))
        {
            return MediaSample.Absent;
        }

        if (session is null)
        {
            return MediaSample.Absent;
        }

        try
        {
            var properties = await session.TryGetMediaPropertiesAsync().AsTask().ConfigureAwait(false);
            var playback = session.GetPlaybackInfo();
            var timeline = session.GetTimelineProperties();

            var position = timeline is null ? (TimeSpan?)null : timeline.Position;
            var duration = timeline is null ? (TimeSpan?)null : timeline.EndTime - timeline.StartTime;
            var artwork = await ReadArtworkAsync(properties).ConfigureAwait(false);

            return new MediaSample(
                HasSession: true,
                Title: Blank(properties?.Title),
                Artist: Blank(properties?.Artist),
                AlbumTitle: Blank(properties?.AlbumTitle),
                State: MediaPlaybackMapping.From(playback?.PlaybackStatus.ToString()),
                Position: position,
                Duration: duration,
                Artwork: artwork,
                CapturedAt: DateTimeOffset.UtcNow);
        }
        catch (Exception exception) when (IsOrdinary(exception))
        {
            return MediaSample.Absent;
        }
    }

    /// <summary>Toggles playback on the current session.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> TogglePlayPauseAsync() => InvokeAsync(session => session.TryTogglePlayPauseAsync());

    /// <summary>Skips to the next track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> NextAsync() => InvokeAsync(session => session.TrySkipNextAsync());

    /// <summary>Goes back to the previous track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> PreviousAsync() => InvokeAsync(session => session.TrySkipPreviousAsync());

    /// <inheritdoc />
    public void Dispose()
    {
        GlobalSystemMediaTransportControlsSessionManager? manager;

        // Claiming the manager and the disposed flag under one lock means a listen that is
        // already past its own check cannot subscribe after this point, which used to leave a
        // handler on the process-wide manager with nothing left to remove it.
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _disposed = true;
            manager = _manager;
            _manager = null;
        }

        if (manager is not null)
        {
            try
            {
                manager.CurrentSessionChanged -= OnCurrentSessionChanged;
            }
            catch (Exception exception) when (IsOrdinary(exception))
            {
                // A manager that is already gone cannot be unsubscribed from twice.
            }
        }

        Changed = null;
    }

    /// <summary>Subscribes to the manager and announces every later change.</summary>
    /// <returns>A task that completes when the subscription is in place.</returns>
    public async Task ListenAsync()
    {
        var manager = await GetManagerAsync().ConfigureAwait(false);

        if (manager is null)
        {
            return;
        }

        // The check and the subscription happen under one lock, so a stop cannot slip between
        // them. Subscribing after the stop would leave a handler on a process-wide object with
        // nothing left to remove it, and every settings change would add one more.
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            try
            {
                manager.CurrentSessionChanged += OnCurrentSessionChanged;
            }
            catch (Exception exception) when (IsOrdinary(exception))
            {
                // Without the event the rail still reads the session on its own cadence.
            }
        }
    }

    private async Task<bool> InvokeAsync(
        Func<GlobalSystemMediaTransportControlsSession, IAsyncOperation<bool>> call)
    {
        if (_disposed)
        {
            return false;
        }

        var manager = await GetManagerAsync().ConfigureAwait(false);
        var session = manager?.GetCurrentSession();

        if (session is null)
        {
            return false;
        }

        try
        {
            return await call(session).AsTask().ConfigureAwait(false);
        }
        catch (Exception exception) when (IsOrdinary(exception))
        {
            return false;
        }
    }

    private async Task<GlobalSystemMediaTransportControlsSessionManager?> GetManagerAsync()
    {
        if (_manager is not null)
        {
            return _manager;
        }

        if (_activationFailed)
        {
            return null;
        }

        try
        {
            _manager = await GlobalSystemMediaTransportControlsSessionManager.RequestAsync()
                .AsTask()
                .ConfigureAwait(false);
        }
        catch (Exception exception) when (IsOrdinary(exception))
        {
            // Remembered so every sample does not retry an activation that cannot work here.
            _activationFailed = true;
            _manager = null;
        }

        return _manager;
    }

    private static async Task<byte[]?> ReadArtworkAsync(
        GlobalSystemMediaTransportControlsSessionMediaProperties? properties)
    {
        var reference = properties?.Thumbnail;

        if (reference is null)
        {
            return null;
        }

        try
        {
            using var stream = await reference.OpenReadAsync().AsTask().ConfigureAwait(false);

            if (stream.Size > MaximumArtworkBytes)
            {
                return null;
            }

            using var reader = new DataReader(stream.GetInputStreamAt(0));
            var loaded = await reader.LoadAsync((uint)stream.Size).AsTask().ConfigureAwait(false);
            var bytes = new byte[loaded];
            reader.ReadBytes(bytes);

            return bytes;
        }
        catch (Exception exception) when (IsOrdinary(exception))
        {
            return null;
        }
    }

    private void OnCurrentSessionChanged(
        GlobalSystemMediaTransportControlsSessionManager sender,
        CurrentSessionChangedEventArgs args) =>
        Changed?.Invoke(this, EventArgs.Empty);

    private static string? Blank(string? value) =>
        string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    private static bool IsOrdinary(Exception exception) =>
        exception is not OutOfMemoryException and not StackOverflowException;
}
