using System.Diagnostics;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Services;

namespace NorlithCleaner;

/// <summary>
/// Reads every metric the rail shows, on one timer.
/// </summary>
/// <remarks>
/// <para>
/// There is one sampler in this program and this is it. It exists only while the rail is
/// enabled: with the rail off, nothing here is constructed and the program has no timer at
/// all, exactly as it did before the rail existed.
/// </para>
/// <para>
/// Sampling happens off the interface thread, because opening counters and asking the drive
/// for its free space can block, and a rail that stutters is worse than one showing a figure
/// a moment late. The result is handed back through <see cref="Sampled"/>, which the window
/// marshals to its own thread.
/// </para>
/// <para>
/// The memory reading is published through the same event the window uses, so the
/// notification-area tooltip shows the same figure whether the rail or the window took it.
/// </para>
/// </remarks>
public sealed class RailSampler : IDisposable
{
    private readonly ShellState _state;
    private readonly IMemorySnapshotProvider _memory;
    private readonly Func<IPdhSource> _createSource;
    private readonly TimeProvider _time;

    private CancellationTokenSource? _cancellation;
    private Task? _loop;
    private CpuSampler? _cpu;
    private GpuSampler? _gpu;
    private DiskSampler? _disk;
    private MediaSessionMonitor? _media;
    private MediaSample? _lastMedia;
    private volatile bool _attentive;
    private volatile bool _paused;
    private bool _disposed;
    private TaskCompletionSource<bool> _wake = NewWake();

    private static TaskCompletionSource<bool> NewWake() =>
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    /// <summary>Creates a sampler that has not started.</summary>
    /// <param name="state">Where readings are published.</param>
    /// <param name="memory">The memory reader the program already uses.</param>
    /// <param name="createSource">Makes one counter source per metric reader.</param>
    /// <param name="time">Where timestamps come from.</param>
    /// <exception cref="ArgumentNullException">An argument is null.</exception>
    public RailSampler(
        ShellState state,
        IMemorySnapshotProvider memory,
        Func<IPdhSource> createSource,
        TimeProvider time)
    {
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(memory);
        ArgumentNullException.ThrowIfNull(createSource);
        ArgumentNullException.ThrowIfNull(time);

        _state = state;
        _memory = memory;
        _createSource = createSource;
        _time = time;
    }

    /// <summary>Raised after each reading, on the thread that took it.</summary>
    public event EventHandler<RailSample>? Sampled;

    /// <summary>Whether the loop is running.</summary>
    public bool IsRunning => _cancellation is not null;

    /// <summary>Starts the loop, or does nothing when it is already running.</summary>
    public void Start()
    {
        if (_cancellation is not null || _disposed)
        {
            return;
        }

        _cancellation = new CancellationTokenSource();

        // The readers are created here rather than in the constructor so that a rail turned
        // off opens no counters, and turning it back on re-reads the adapter list.
        _cpu = new CpuSampler(_createSource(), _time);
        _gpu = new GpuSampler(_createSource(), _time);
        _disk = new DiskSampler(_createSource(), _time);
        _media = new MediaSessionMonitor();

        // A track ending is a change worth showing at once, not at the next tick. The event
        // wakes the loop; the subscription itself fails quietly on a machine with no player.
        _media.Changed += OnMediaChanged;
        _ = _media.ListenAsync();

        _loop = Task.Run(() => LoopAsync(_cancellation.Token));
    }

    /// <summary>Stops the loop and closes every counter it opened.</summary>
    public void Stop()
    {
        var loop = _loop;
        var cancellation = _cancellation;
        _loop = null;
        _cancellation = null;

        if (cancellation is not null)
        {
            cancellation.Cancel();
        }

        // The loop may be inside a reading that uses the readers below. It is given a moment
        // to leave before they are closed, rather than being pulled from under it.
        _wake.TrySetResult(true);

        if (loop is not null)
        {
            try
            {
                _ = loop.Wait(TimeSpan.FromMilliseconds(250));
            }
            catch (AggregateException)
            {
                // The loop reports its own failures; stopping is the outcome that matters.
            }
        }

        cancellation?.Dispose();

        if (_media is not null)
        {
            _media.Changed -= OnMediaChanged;
        }

        _cpu?.Dispose();
        _gpu?.Dispose();
        _disk?.Dispose();
        _media?.Dispose();
        _cpu = null;
        _gpu = null;
        _disk = null;
        _media = null;
        _lastMedia = null;
    }

    /// <summary>
    /// Asks for a reading immediately, without changing the cadence.
    /// </summary>
    /// <remarks>
    /// Used when the rail reappears, when a track changes and after a cleanup: these are the
    /// moments a figure two seconds old looks like a figure that is wrong.
    /// </remarks>
    public void RequestSample()
    {
        if (_cancellation is not null)
        {
            _wake.TrySetResult(true);
        }
    }

    /// <summary>Says whether the rail is being used, which chooses the cadence.</summary>
    /// <param name="attentive">
    /// Whether the rail is hovered or open, or the main window is on screen.
    /// </param>
    public void SetAttentive(bool attentive) => _attentive = attentive;

    /// <summary>Stops taking readings without closing the counters.</summary>
    /// <param name="paused">Whether the rail is hidden by another program.</param>
    public void SetPaused(bool paused) => _paused = paused;

    /// <summary>Starts or pauses whatever is playing.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> ToggleMediaAsync() =>
        _media?.TogglePlayPauseAsync() ?? Task.FromResult(false);

    /// <summary>Skips to the next track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> NextMediaAsync() =>
        _media?.NextAsync() ?? Task.FromResult(false);

    /// <summary>Goes back to the previous track.</summary>
    /// <returns>True when the player accepted the command.</returns>
    public Task<bool> PreviousMediaAsync() =>
        _media?.PreviousAsync() ?? Task.FromResult(false);

    /// <summary>Takes one reading now, on the calling thread.</summary>
    /// <returns>The reading, or null when the sampler is not running.</returns>
    public RailSample? SampleNow()
    {
        if (_cpu is null || _gpu is null || _disk is null)
        {
            return null;
        }

        var sample = Compose();

        Publish(sample);

        return sample;
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        Stop();
        Sampled = null;
    }

    private async Task LoopAsync(CancellationToken token)
    {
        // The first reading is taken as soon as the rail exists, so the gauges are filled in
        // before anyone can hover them.
        await TickAsync(token).ConfigureAwait(false);

        while (!token.IsCancellationRequested)
        {
            try
            {
                var wake = _wake;
                using var delayCancellation = CancellationTokenSource.CreateLinkedTokenSource(token);
                var delay = Task.Delay(
                    SamplingCadence.IntervalFor(_attentive),
                    _time,
                    delayCancellation.Token);

                // A requested reading interrupts the wait; otherwise the wait is the cadence.
                await Task.WhenAny(delay, wake.Task).ConfigureAwait(false);
                delayCancellation.Cancel();

                if (wake.Task.IsCompleted)
                {
                    _wake = NewWake();
                }
            }
            catch (OperationCanceledException)
            {
                return;
            }

            if (token.IsCancellationRequested)
            {
                return;
            }

            await TickAsync(token).ConfigureAwait(false);
        }
    }

    private async Task TickAsync(CancellationToken token)
    {
        if (_paused || token.IsCancellationRequested)
        {
            return;
        }

        // The media session is read first so the sample below carries the current track
        // rather than the one before it; its event wakes this loop when that changes.
        await ReadMediaAsync(token).ConfigureAwait(false);

        try
        {
            var sample = await Task.Run(Compose, token).ConfigureAwait(false);

            Publish(sample);
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception exception) when (exception is not OutOfMemoryException)
        {
            // A reader that fails takes its own gauge down, never the rail: the reason is in
            // the sample it produced, and a crash here would take the whole program.
            Debug.WriteLine("rail sample failed: " + exception.Message);
        }
    }

    private async Task ReadMediaAsync(CancellationToken token)
    {
        // Captured once: the editor thread can clear the field while this is waiting.
        var media = _media;

        if (media is null || token.IsCancellationRequested)
        {
            return;
        }

        try
        {
            var reading = await media.ReadAsync().ConfigureAwait(false);

            _lastMedia = reading.HasSession || reading.State != MediaPlayback.None
                ? reading
                : null;
        }
        catch (Exception exception) when (exception is not OutOfMemoryException and not StackOverflowException)
        {
            // A player that went away between the event and the read is ordinary. The rail
            // keeps its last reading until the next one.
            Debug.WriteLine("rail media read failed: " + exception.Message);
        }
    }

    private void OnMediaChanged(object? sender, EventArgs e) => RequestSample();

    private RailSample Compose()
    {
        // AsTask first: a ValueTask may only be awaited once, and this runs inside Task.Run,
        // so blocking here is off the interface thread and safe.
        var memory = _memory.GetSnapshotAsync().AsTask().GetAwaiter().GetResult();
        var capturedAt = _time.GetUtcNow();

        var battery = BatterySampler.Sample();

        return new RailSample(
            _cpu!.Sample(),
            _gpu!.Sample(),
            memory,
            _disk!.Sample(),
            battery is { Present: true } ? battery : null,
            _lastMedia,
            capturedAt);
    }

    private void Publish(RailSample sample)
    {
        _state.PublishMemory(sample.Memory);
        Sampled?.Invoke(this, sample);
    }
}
