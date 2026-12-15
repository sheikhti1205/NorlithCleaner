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
    private long _captureSequence;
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

    /// <summary>
    /// The last capture sequence handed out, which a history reset records so samples
    /// started on the old timeline can be told apart from samples captured after it.
    /// </summary>
    public long CaptureWatermark => Volatile.Read(ref _captureSequence);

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
        var cpu = new CpuSampler(_createSource(), _time);
        var gpu = new GpuSampler(_createSource(), _time);
        var disk = new DiskSampler(_createSource(), _time);
        var media = new MediaSessionMonitor();

        _cpu = cpu;
        _gpu = gpu;
        _disk = disk;
        _media = media;

        // A track ending is a change worth showing at once, not at the next tick. The event
        // wakes the loop; the subscription itself fails quietly on a machine with no player.
        media.Changed += OnMediaChanged;
        _ = media.ListenAsync();

        var token = _cancellation.Token;

        // The loop is handed the readers it will use. They are its own until it returns: it
        // is the only thing reading them, and it closes them on the way out. Nothing else
        // touches them after Stop, so a reading in flight can finish instead of being pulled
        // out from under the thread using it.
        _loop = Task.Run(() => LoopAsync(cpu, gpu, disk, media, token));
    }

    /// <summary>Stops the loop. It closes every counter it opened when it returns.</summary>
    /// <remarks>
    /// The loop may be inside a native read that cannot be cancelled, so it is given a moment
    /// to leave. If it has not left by then it still owns the readers and closes them itself,
    /// which is why nothing here disposes them: closing a counter under a read is a fault, and
    /// closing them a moment later costs nothing.
    /// </remarks>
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

        // The loop holds its own references from here on, so these are only what a caller
        // asking for a reading would use, and there is nothing running to serve it.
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
        if (_cpu is not { } cpu || _gpu is not { } gpu || _disk is not { } disk)
        {
            return null;
        }

        var sample = Compose(cpu, gpu, disk);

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

    private async Task LoopAsync(
        CpuSampler cpu,
        GpuSampler gpu,
        DiskSampler disk,
        MediaSessionMonitor media,
        CancellationToken token)
    {
        try
        {
            // The first reading is taken as soon as the rail exists, so the gauges are filled
            // in before anyone can hover them.
            await TickAsync(cpu, gpu, disk, media, token).ConfigureAwait(false);

            while (!token.IsCancellationRequested)
            {
                try
                {
                    var wake = _wake;
                    using var delayCancellation =
                        CancellationTokenSource.CreateLinkedTokenSource(token);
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

                await TickAsync(cpu, gpu, disk, media, token).ConfigureAwait(false);
            }
        }
        finally
        {
            // This loop is the last thing using the readers, so it is what closes them. That
            // holds whether it stopped promptly or was still inside a native read when the
            // sampler was told to stop.
            media.Changed -= OnMediaChanged;

            cpu.Dispose();
            gpu.Dispose();
            disk.Dispose();
            media.Dispose();
        }
    }

    private async Task TickAsync(
        CpuSampler cpu,
        GpuSampler gpu,
        DiskSampler disk,
        MediaSessionMonitor media,
        CancellationToken token)
    {
        if (_paused || token.IsCancellationRequested)
        {
            return;
        }

        // The media session is read first so the sample below carries the current track
        // rather than the one before it; its event wakes this loop when that changes.
        await ReadMediaAsync(media, token).ConfigureAwait(false);

        try
        {
            var sample = await Task.Run(() => Compose(cpu, gpu, disk), token).ConfigureAwait(false);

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

    private async Task ReadMediaAsync(MediaSessionMonitor media, CancellationToken token)
    {
        if (token.IsCancellationRequested)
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

    private RailSample Compose(CpuSampler cpu, GpuSampler gpu, DiskSampler disk)
    {
        // AsTask first: a ValueTask may only be awaited once, and this runs inside Task.Run,
        // so blocking here is off the interface thread and safe.
        var memory = _memory.GetSnapshotAsync().AsTask().GetAwaiter().GetResult();

        // The sequence is taken immediately before the clock so every sample captured
        // before a history reset carries a number the reset's watermark already covers.
        var sequence = Interlocked.Increment(ref _captureSequence);
        var capturedAt = _time.GetUtcNow();

        var battery = BatterySampler.Sample();

        return new RailSample(
            cpu.Sample(),
            gpu.Sample(),
            memory,
            disk.Sample(),
            battery is { Present: true } ? battery : null,
            _lastMedia,
            capturedAt,
            sequence);
    }

    private void Publish(RailSample sample)
    {
        _state.PublishMemory(sample.Memory);
        Sampled?.Invoke(this, sample);
    }
}
